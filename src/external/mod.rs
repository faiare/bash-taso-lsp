//! 外部のコマンドと、その結果の控え。
//!
//! 起動は、必ず [`process::run`] を通す。コマンドがなくても、ほかの機能は動く。

pub mod executables;
pub mod explainshell;
pub mod process;

use crate::documentation::Documentation;
use executables::Executables;

/// サーバーの動く間、写しどうしで共有するもの。どれも、別のスレッドから使える。
#[derive(Default)]
pub struct Tools {
    pub documentation: Documentation,
    pub executables: Executables,
}

impl Tools {
    /// 設定が変わった。見つからなかったコマンドも、もう一度探す。
    pub fn settings_changed(&self) {
        self.documentation.clear();
    }

    /// ディスクの中身が変わったかもしれない。
    pub fn disk_changed(&self) {
        self.documentation.clear();
    }
}
