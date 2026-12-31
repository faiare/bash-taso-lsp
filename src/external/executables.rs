// Ported from bash-language-server (MIT, Copyright (c) 2018 Mads Hartmann): server/src/executables.ts @ e80ae931e3c85188594d8c2600036d62d3dec245
//! `PATH` のコマンド。

use std::collections::BTreeSet;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use crate::sourcing::without_tilde;

/// `PATH` のコマンドの名前。初めて要るときに集める。
#[derive(Default)]
pub struct Executables(OnceLock<BTreeSet<String>>);

impl Executables {
    /// 決まった名前だけのもの。
    #[must_use]
    pub fn of(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self(OnceLock::from(
            names.into_iter().map(Into::into).collect::<BTreeSet<_>>(),
        ))
    }

    /// `path` は、`PATH` と同じ書き方の、ディレクトリの並び。
    #[must_use]
    pub fn from_path(path: &OsStr) -> Self {
        let directories = env::split_paths(path);
        Self::of(
            directories
                .flat_map(|directory| found_in(&without_tilde(&directory.to_string_lossy()))),
        )
    }

    /// 名前の順。
    pub fn names(&self) -> &BTreeSet<String> {
        self.0.get_or_init(|| {
            let path = env::var_os("PATH").unwrap_or_default();
            Self::from_path(&path).0.into_inner().unwrap_or_default()
        })
    }

    /// `PATH` のコマンドの名前か、実行できるファイルの絶対パスか。
    #[must_use]
    pub fn contains(&self, command: &str) -> bool {
        // Windows の共有フォルダーは、確かめるだけで、相手に認証の情報を送ることがある。
        if cfg!(windows) && command.starts_with(['\\', '/']) {
            return false;
        }
        let path = Path::new(command);
        if path.is_absolute() {
            is_executable(path)
        } else {
            self.names().contains(command)
        }
    }
}

/// ディレクトリのすぐ下のコマンド。`path` そのものがコマンドなら、その名前。
fn found_in(path: &Path) -> Vec<String> {
    let name = |path: &Path| {
        let name = path.file_name()?.to_str()?;
        is_executable(path).then(|| name.to_owned())
    };
    match fs::read_dir(path) {
        Ok(entries) => {
            let paths = entries.flatten().map(|entry| entry.path());
            paths.filter_map(|path| name(&path)).collect()
        }
        Err(_) => name(path).into_iter().collect(),
    }
}

/// リンクは、行き先を見る。
pub(super) fn is_executable(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    // 許可の印だけでは、サーバーを動かしている利用者が実行できるかは分からない。
    #[cfg(unix)]
    let is_allowed = rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok();
    #[cfg(not(unix))]
    let is_allowed = true;
    metadata.is_file() && is_allowed
}
