//! 尋ねられた位置の語と、そこから見える宣言と、その説明。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bash_taso_lsp::declarations::SymbolKind;
use bash_taso_lsp::describe::{comment_above, describe, fenced};
use bash_taso_lsp::folders::Folders;
use bash_taso_lsp::index::{Index, Summary};
use bash_taso_lsp::origin::{Origin, Visible, symbol_at, word_at};
use bash_taso_lsp::sources::Sources;
use bash_taso_lsp::syntax::Tree;

/// 開いている文書だけを読むもの。
struct Files(HashMap<PathBuf, Arc<Tree>>);

impl Sources for Files {
    fn tree(&self, path: &Path) -> Option<Arc<Tree>> {
        self.0.get(path).cloned()
    }

    fn text(&self, path: &Path) -> Option<Arc<str>> {
        Some(self.tree(path)?.source.clone())
    }
}

/// `files` の初めのものを尋ねる。`links` は、初めのものが `source` するもの。
fn with_origin<T>(
    files: &[(&str, &str)],
    links: &[&str],
    everything: bool,
    ask: impl FnOnce(&Origin) -> T,
) -> T {
    let trees = files.iter().map(|(path, source)| {
        let tree = Arc::new(Tree::parse(*source));
        (PathBuf::from(path), tree)
    });
    let sources = Files(trees.collect());
    let path = Path::new(files[0].0);
    let index = Index::new(sources.0.iter().map(|(file, tree)| {
        let mut summary = Summary::new(tree, file).resolved(file, &Folders::default(), None);
        if file == path {
            let targets = summary.sources.iter_mut().zip(links);
            targets.for_each(|(source, link)| source.target = Some(Path::new(link).into()));
        }
        (Arc::from(&**file), Arc::new(summary))
    }));
    let tree = sources.tree(path).unwrap();
    ask(&Origin {
        index: &index,
        sources: &sources,
        path,
        tree: &tree,
        everything,
    })
}

fn at(source: &str, needle: &str) -> u32 {
    source.find(needle).unwrap().try_into().unwrap()
}

#[test]
fn words_are_nodes_without_children() {
    let source = "\
if a; then
  rm npm-install-$x.sh
else
  ret=$?   # note
fi
read -r \"name\"
";
    let tree = Tree::parse(source);
    let word = |needle: &str, after: u32| word_at(&tree, at(source, needle) + after);
    assert_eq!(word("  rm", 0), None);
    assert_eq!(word("  rm", 1), None);
    assert_eq!(word("rm npm", 0), Some("rm"));
    assert_eq!(word("rm npm", 1), Some("rm"));
    assert_eq!(word("rm npm", 2), None);
    assert_eq!(word("npm", 0), Some("npm-install-"));
    assert_eq!(word("else", 2), Some("else"));
    assert_eq!(word("ret=", 0), Some("ret"));
    assert_eq!(word("ret=", 3), Some("="));
    assert_eq!(word("# note", 3), Some("# note"));
    // 入力先では、引用符を除いた名前。終わりに接していてもよい。
    assert_eq!(word("name", 0), Some("name"));
    assert_eq!(word("name", 4), Some("name"));
    let end = u32::try_from(source.len()).unwrap();
    assert_eq!(word_at(&tree, end), None);
}

#[test]
fn symbols_are_names_of_variables_and_functions() {
    let source = "f() { echo \"$a\" b; }\nread -ra 'c'\n: ${d}\n";
    let tree = Tree::parse(source);
    let symbol = |needle: &str| {
        let found = symbol_at(&tree, at(source, needle))?;
        assert_eq!(found.range.of(source), found.word);
        Some((found.word, found.kind))
    };
    assert_eq!(symbol("f()"), Some(("f", SymbolKind::Function)));
    assert_eq!(symbol("echo"), Some(("echo", SymbolKind::Function)));
    assert_eq!(symbol("a\""), Some(("a", SymbolKind::Variable)));
    assert_eq!(symbol("c'"), Some(("c", SymbolKind::Variable)));
    assert_eq!(symbol("d}"), Some(("d", SymbolKind::Variable)));
    for other in ["$a", " b;", "b;", "{ echo", "-ra"] {
        assert_eq!(symbol(other), None, "{other}");
    }
}

fn found(visible: &[Visible]) -> Vec<String> {
    let names = visible.iter().map(|one| {
        let path = one.path.display();
        format!("{path}:{}", one.symbol.name)
    });
    names.collect()
}

#[test]
fn sourced_declarations_are_visible_after_the_own_ones() {
    let files = [
        ("/p/main.sh", "source ./lib.sh\nred=1\necho $red\n"),
        (
            "/p/lib.sh",
            "red=1\n# paints\nblue() { :; }\nif x; then hidden=1; fi\n",
        ),
        ("/p/other.sh", "green=1\n"),
    ];
    let links = ["/p/lib.sh"];
    let end = u32::try_from(files[0].1.len()).unwrap();
    with_origin(&files, &links, false, |origin| {
        let visible = origin.visible(end);
        let expected = ["/p/main.sh:red", "/p/lib.sh:red", "/p/lib.sh:blue"];
        assert_eq!(found(&visible), expected);
        assert_eq!(visible[2].comment, Some("paints"));
        let unique = origin.unique(visible);
        assert_eq!(found(&unique), ["/p/main.sh:red", "/p/lib.sh:blue"]);
        assert_eq!(found(&origin.declared("red", end)), expected[..2]);
        assert_eq!(found(&origin.declared("green", end)), [""; 0]);
        // 書かれる前の行では、`source` したものだけ。
        assert_eq!(found(&origin.declared("red", 0)), ["/p/lib.sh:red"]);
    });
    with_origin(&files, &links, true, |origin| {
        assert_eq!(found(&origin.declared("green", end)), ["/p/other.sh:green"]);
        assert_eq!(origin.visible(end).len(), 4);
    });
}

#[test]
fn comments_right_above_are_read() {
    let source = "\
# far

# doc for two
  #  has two lines
two() { :; }
#
# last
three=1 # beside
four=1
";
    let tree = Tree::parse(source);
    let comment = |line| comment_above(&tree, line);
    assert_eq!(comment(4).as_deref(), Some("doc for two\n has two lines"));
    assert_eq!(comment(7).as_deref(), Some("\nlast"));
    for line in [0, 2, 8, 99] {
        assert_eq!(comment(line), None, "{line}");
    }
    let tree = Tree::parse("# one\r\n# two\r\nx=1\r\n");
    assert_eq!(comment_above(&tree, 2).as_deref(), Some("one\ntwo"));
}

#[test]
fn declarations_are_described_with_their_place_and_comment() {
    let files = [
        (
            "/p/app/main.sh",
            "source ../lib/a.sh\n# mine\nown=1\nplain=1\n",
        ),
        ("/p/lib/a.sh", "# prints ``` marks\nshow() { :; }\n"),
    ];
    with_origin(&files, &["/p/lib/a.sh"], false, |origin| {
        let text = |name: &str, markdown| {
            let found = origin.declared(name, u32::MAX);
            describe(origin, &found[0], markdown)
        };
        assert_eq!(
            text("own", true),
            "Variable: **own** - *defined on line 3*\n\n```txt\nmine\n```"
        );
        assert_eq!(
            text("own", false),
            "Variable: own - defined on line 3\n\nmine"
        );
        assert_eq!(
            text("plain", true),
            "Variable: **plain** - *defined on line 4*"
        );
        assert_eq!(
            text("show", true),
            "Function: **show** - *defined in ../lib/a.sh*\n\n````txt\nprints ``` marks\n````"
        );
    });
}

#[test]
fn fences_are_longer_than_those_inside() {
    assert_eq!(fenced("sh", "a"), "```sh\na\n```");
    assert_eq!(fenced("", "`` ` ``"), "```\n`` ` ``\n```");
    assert_eq!(fenced("", "`````"), "``````\n`````\n``````");
}
