//! 文書の URI と、索引などで使う名前（パス）の対応。
//!
//! `file:` の文書の名前は、ディスクのパス。ほかの文書（保存していないものなど）の名前は、URI の `/` を NUL に
//! 替えたもの。NUL はディスクのパスにも URI にも書けないので、どのファイルとも重ならず、読もうとしても必ず
//! 失敗する。`/` で始まらないので、どのディレクトリの中でもない。

use std::path::PathBuf;

use lsp_types::Uri;
use taso_lsp_base::uri::is_file;

pub use taso_lsp_base::uri::{from_path, to_path};

/// `uri` の指す文書の名前。`file:` でも、ディスクの場所にならないものは `None`。
pub fn name(uri: &Uri) -> Option<PathBuf> {
    if is_file(uri) {
        return to_path(uri);
    }
    let name = uri.as_str().replace('/', "\0");
    // `/` のない URI も、ディスクの相対パスと重ならないようにする。
    Some(PathBuf::from(format!("\0{name}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_documents_have_names_that_no_file_has() {
        for uri in ["untitled:Untitled-1", "untitled:/p/a.sh", "git:/p/a.bats"] {
            let name = name(&uri.parse().unwrap()).unwrap();
            assert!(name.is_relative() && name.iter().count() == 1, "{name:?}");
            assert!(std::fs::read(&name).is_err());
        }
        assert_eq!(name(&"file://host/a.sh".parse().unwrap()), None);
        let bats = name(&"git:/p/a.bats".parse().unwrap()).unwrap();
        assert!(crate::sourcing::is_bats(&bats));
    }
}
