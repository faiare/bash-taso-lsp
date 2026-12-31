// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/util/sourcing.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! `source`・`.`（Bats では `load` も）の行き先。
//!
//! 構文木から読み取ること（[`commands`]）と、ディスクで確かめること（[`Finder`]）を分ける。編集のたびに
//! ディスクを見ないためと、ファイルが増減したときに、構文木なしで確かめ直すため。

use std::cell::OnceCell;
use std::env;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::directive::{self, Directive};
use crate::syntax::{Kind, Node, Tree};
use crate::text::TextRange;

/// ほかのファイルを読み込む命令。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceCommand {
    pub range: TextRange,
    pub wanted: Wanted,
    /// 見つかったファイル。
    pub target: Option<Arc<Path>>,
}

/// 書かれた行き先。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Wanted {
    Path(Box<str>),
    /// 実行しないと決まらない。
    Dynamic,
}

/// `file` の名前からして、Bats の試験か。
#[must_use]
pub fn is_bats(file: &Path) -> bool {
    file.extension()
        .is_some_and(|extension| extension == "bats")
}

/// 木の中の、ほかのファイルを読み込む命令。`target` は、まだ探していない。
#[must_use]
pub fn commands(tree: &Tree, is_bats: bool) -> Vec<SourceCommand> {
    let nodes = tree.root().descendants();
    let found = nodes.filter_map(|node| {
        Some(SourceCommand {
            range: node.range(),
            wanted: wanted(node, is_bats)?,
            target: None,
        })
    });
    found.collect()
}

fn wanted(command: Node, is_bats: bool) -> Option<Wanted> {
    if command.kind() != Kind::Command {
        return None;
    }
    let mut children = command.named_children();
    let name = children.next()?;
    let argument = children.next()?;
    let is_sourcing = match name.text() {
        "source" | "." => true,
        "load" => is_bats,
        _ => false,
    };
    if name.kind() != Kind::CommandName || !is_sourcing {
        return None;
    }

    let mut from_directive = None;
    if let Some(comment) = directive_above(command) {
        let mut source = None;
        let mut folder = None;
        let mut is_silenced = false;
        for directive in directive::parse(comment) {
            match directive {
                Directive::Source(path) => source = source.or(Some(path)),
                Directive::SourcePath(path) => folder = folder.or(Some(path)),
                Directive::Disable(rules) => is_silenced |= directive::disables(rules, 1091),
            }
        }
        match source {
            Some("/dev/null") => return None,
            Some(path) => return Some(Wanted::Path(path.into())),
            None if is_silenced => return None,
            None => {}
        }
        from_directive = folder
            .filter(|folder| *folder != "SCRIPTDIR" && argument.kind() == Kind::Word)
            .map(|folder| format!("{folder}/{}", argument.text()));
    }
    let path = from_directive
        .or_else(|| argument.static_string().map(Into::into))
        .or_else(|| after_expansion(argument));
    Some(path.map_or(Wanted::Dynamic, |path| Wanted::Path(path.into())))
}

/// 命令のすぐ上の、ShellCheck のコメント。`&&` などでつないだときは、つないだ全体の上。
fn directive_above(command: Node<'_>) -> Option<&str> {
    let mut target = command;
    while let Some(parent) = target.parent()
        && parent.kind() == Kind::List
        && parent.first_named_child() == Some(target)
    {
        target = parent;
    }
    let comment = target.previous_sibling()?;
    let is_directive = comment.kind() == Kind::Comment && comment.text().contains("shellcheck");
    is_directive.then(|| comment.text())
}

/// `"$DIR/a.sh"` のように、初めの 1 つだけが展開で、すぐ `/` の続くものを、`./a.sh` とみなす。
fn after_expansion(argument: Node) -> Option<String> {
    let rest = match argument.kind() {
        Kind::String => after_expansion_in_string(argument)?.to_owned(),
        Kind::Concatenation => {
            let mut parts = argument.named_children();
            let first = parts.next()?;
            let mut rest = if first.is_expansion() {
                String::new()
            } else {
                after_expansion_in_string(first)?.to_owned()
            };
            for part in parts {
                rest.push_str(&part.static_string()?);
            }
            rest
        }
        _ => return None,
    };
    rest.starts_with('/').then(|| format!(".{rest}"))
}

/// 引用符の中の、初めの展開の後ろ。後ろが決まらなければ `None`。
fn after_expansion_in_string(string: Node<'_>) -> Option<&str> {
    let mut children = string.named_children();
    let expansion = children.next().filter(|child| child.is_expansion())?;
    if children.any(|child| child.kind() != Kind::StringContent) {
        return None;
    }
    let text = string.text();
    let inner = text.get(1..text.len().checked_sub(1)?)?;
    inner.strip_prefix(expansion.text())
}

/// 行き先をディスクで探すもの。
pub struct Finder<'a> {
    /// 相対パスの起点。先のものを優先する。
    roots: Vec<&'a Path>,
    is_bats: bool,
    /// 起点とその上のディレクトリと、リンクをたどった先。内側が先で、初めて要るときに調べる。
    above: OnceCell<Vec<(&'a Path, PathBuf)>>,
}

impl<'a> Finder<'a> {
    /// `file` の中の命令の行き先を探す。`folder` は、それを含む作業フォルダー。
    #[must_use]
    pub fn new(file: &'a Path, folder: Option<&'a Path>) -> Self {
        // `file:` でない文書には、ディスクの場所がない。
        let directory = file.is_absolute().then(|| file.parent()).flatten();
        Self {
            roots: directory.into_iter().chain(folder).collect(),
            is_bats: is_bats(file),
            above: OnceCell::new(),
        }
    }

    /// 普通のファイルだけを返す。名前付きパイプなどは、読むと止まる。
    #[must_use]
    pub fn find(&self, wanted: &Wanted) -> Option<Arc<Path>> {
        let Wanted::Path(written) = wanted else {
            return None;
        };
        // Windows の共有フォルダーは、確かめるだけで、相手に認証の情報を送ることがある。
        if cfg!(windows) && is_shared(written) {
            return None;
        }
        let written = without_tilde(written);
        // Bats の `load` は、拡張子を省ける。
        let with_extension = self.is_bats.then(|| {
            let mut path = written.clone().into_os_string();
            path.push(".bash");
            PathBuf::from(path)
        });
        let candidates = || std::iter::once(&written).chain(&with_extension);
        let existing = |path: PathBuf| {
            let path = normalized(&path);
            path.is_file().then(|| path.into())
        };
        if written.is_absolute() {
            return candidates().find_map(|path| existing(path.clone()));
        }
        let mut roots = self.roots.iter();
        let found =
            roots.find_map(|root| candidates().find_map(|path| existing(root.join(path))))?;
        Some(self.without_links(&found).unwrap_or(found))
    }

    /// 途中のディレクトリのリンクを、行き先に替えたもの。
    ///
    /// 自分のディレクトリへのリンク `a` があると、`. a/x.sh` と書いた `x.sh` は、`a/x.sh`・`a/a/x.sh`・… と、
    /// 違うファイルとして際限なくたどれてしまう。相手の開いた文書と同じパスになるよう、起点より上のリンクは
    /// 書かれたままにする。
    fn without_links(&self, path: &Path) -> Option<Arc<Path>> {
        let directory = path.parent()?;
        // 起点か、その上のディレクトリなら、新しくたどったリンクはない。
        if self.roots.iter().any(|root| root.starts_with(directory)) {
            return None;
        }
        let real = directory.canonicalize().ok()?;
        let above = self.above.get_or_init(|| {
            let mut above: Vec<&Path> = Vec::new();
            for directory in self.roots.iter().flat_map(|root| root.ancestors()) {
                if !above.contains(&directory) {
                    above.push(directory);
                }
            }
            // どのディレクトリも含むルートは、最後にする。
            above.sort_by_key(|directory| directory.parent().is_none());
            let above = above.into_iter();
            above
                .filter_map(|directory| Some((directory, directory.canonicalize().ok()?)))
                .collect()
        });
        let found = above.iter().find_map(|(written, known)| {
            let inner = real.strip_prefix(known).ok()?;
            Some(written.join(inner))
        });
        Some(found?.join(path.file_name()?).into())
    }
}

/// `\\server\share\a.sh` のような、別の機械のファイル。`\\.\pipe\` なども同じ形。
fn is_shared(path: &str) -> bool {
    let is_separator = |byte: &u8| matches!(byte, b'\\' | b'/');
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[..2].iter().all(is_separator)
}

/// 初めの `~` を、ホームディレクトリにしたもの。
#[must_use]
pub fn without_tilde(path: &str) -> PathBuf {
    let rest = path.strip_prefix('~');
    let rest = rest.filter(|rest| rest.is_empty() || rest.starts_with('/'));
    match rest.zip(env::home_dir()) {
        Some((rest, home)) => home.join(rest.trim_start_matches('/')),
        None => path.into(),
    }
}

/// `.` と `..` を、書かれたまま除いたもの。
#[must_use]
pub fn normalized(path: &Path) -> PathBuf {
    let mut found = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if found.file_name().is_some() => {
                found.pop();
            }
            Component::ParentDir if found.has_root() => {}
            part => found.push(part),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    // Windows でしか通らない所も、どの環境でも確かめる。
    #[test]
    fn shared_folders_of_windows_are_recognized() {
        for path in [r"\\host\a.sh", "//host/a.sh", r"\/host/a", r"\\.\pipe\a"] {
            assert!(is_shared(path), "{path}");
        }
        for path in ["", "/", "/a//b.sh", r"C:\a.sh", "a.sh", "é"] {
            assert!(!is_shared(path), "{path}");
        }
    }
}
