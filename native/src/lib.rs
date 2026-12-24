//! pita Win32 ネイティブ版のライブラリ部分。
//!
//! `core` は Tauri 版 `src/lib/*.ts` の純粋ロジックを移植したもので、
//! Windows 依存を持たない (Linux でも `cargo test --lib` が通る)。
//! UI / Win32 シェルは `src/main.rs` 側が担い、ここを呼ぶ。

pub mod core;

// シェル側の履歴・キュー表現。Windows依存が無いため lib に置き、
// 検索（NFKC）や定型文編集の純粋ロジックを Linux でもテストできるようにする。
pub mod model;

// 保存・バックアップ・更新 (担当C)。DPAPI/WinHTTP 部分は cfg(windows)。
pub mod backup;
pub mod storage;
pub mod update;

// コマンドラインインターフェース (担当D)。main.rs への接続は cli.rs 冒頭のTODO参照。
pub mod cli;
pub mod settings;
pub mod icon;
pub mod png;
pub mod sync;
pub mod theme;
pub mod icon_resource;
