//! 標準エラーへの記録。どこまで書くかは、設定 `logLevel` と環境変数 `BASH_IDE_LOG_LEVEL` で決まる。
//!
//! 標準出力は LSP の通信に使う。記録は英語で書く。

use std::env;
use std::sync::atomic::{AtomicU8, Ordering};

pub const VARIABLE: &str = "BASH_IDE_LOG_LEVEL";

/// 下のものほど多く書く。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warning,
    #[default]
    Info,
    Debug,
}

impl Level {
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        Some(match name {
            "error" => Self::Error,
            "warning" => Self::Warning,
            "info" => Self::Info,
            "debug" => Self::Debug,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }
}

static LEVEL: AtomicU8 = AtomicU8::new(Level::Info as u8);

/// 環境変数の値にする。
pub fn set_from_environment() {
    let Ok(name) = env::var(VARIABLE) else {
        return;
    };
    match Level::of(&name) {
        Some(level) => set(level),
        None => write(
            Level::Warning,
            &format!("ignored an unknown {VARIABLE}: {name:?}"),
        ),
    }
}

pub fn set(level: Level) {
    LEVEL.store(level as u8, Ordering::Relaxed);
}

#[must_use]
pub fn is_enabled(level: Level) -> bool {
    level as u8 <= LEVEL.load(Ordering::Relaxed)
}

/// [`log!`] から呼ぶ。
pub fn write(level: Level, message: &str) {
    // 制御文字で、端末の表示を書き換えられないようにする。
    let message = message.escape_debug().to_string().replace("\\\"", "\"");
    eprintln!("{}: {message}", level.name());
}

/// `log!(Warning, "cannot read {path}")`。書かない段階なら、文を組み立てない。
macro_rules! log {
    ($level:ident, $($message:tt)+) => {
        if $crate::log::is_enabled($crate::log::Level::$level) {
            $crate::log::write($crate::log::Level::$level, &format!($($message)+));
        }
    };
}
pub(crate) use log;
