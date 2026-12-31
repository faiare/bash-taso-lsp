//! 外部のコマンドと、その結果の控え。
//!
//! 起動は、必ず [`process::run`] を通す。コマンドがなくても、ほかの機能は動く。

pub mod executables;
pub mod process;
pub mod shellcheck;

use executables::Executables;
use shellcheck::Shellcheck;

/// サーバーの動く間、写しどうしで共有するもの。どれも、別のスレッドから使える。
#[derive(Default)]
pub struct Tools {
    pub executables: Executables,
    pub shellcheck: Shellcheck,
}

impl Tools {
    /// 設定が変わった。見つからなかったコマンドも、もう一度探す。
    pub fn settings_changed(&self) {
        self.shellcheck.settings_changed();
    }

    /// ディスクの中身が変わったかもしれない。
    pub fn disk_changed(&self) {
        self.shellcheck.disk_changed();
    }
}
