//! Bash の言語サーバー。
//!
//! 依存は、下から上への一方向: 構文解析 → 宣言・`source` → 索引 → 機能 → [`server`]。機能の層は、LSP を知らない。

pub mod actions;
pub mod completion;
pub mod declarations;
pub mod definition;
pub mod describe;
pub mod diagnostics;
pub mod dialect;
pub mod directive;
pub mod documentation;
pub mod editorconfig;
pub mod external;
pub mod folders;
pub mod formatting;
pub mod glob;
pub mod hover;
pub mod html;
pub mod index;
pub mod locale;
pub mod log;
pub mod origin;
pub mod project;
pub mod references;
pub mod rename;
pub mod server;
pub mod settings;
pub mod sources;
pub mod sourcing;
pub mod symbols;
pub mod syntax;
pub mod text;
