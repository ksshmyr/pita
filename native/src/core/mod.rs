//! コアロジック: Tauri 版 `~/workspace/pita-clone/src/lib/` の移植。
//!
//! 対応表:
//! - `history.ts`     -> [`history`]
//! - `exclude.ts`     -> [`exclude`]
//! - `app-exclude.ts` -> [`app_exclude`]
//! - `fifo.ts`        -> [`fifo`]
//! - `templates.ts`   -> [`templates`]
//! - `macro.ts`       -> [`macro_expand`] (`macro` は Rust のキーワードのため)
//! - `hotkey.ts`      -> [`hotkey`]
//! - `hint.ts`        -> [`hint`]
//! - `position.ts`    -> [`position`]
//!
//! 方針: 仕様 (判定・文言・上限・並び順) は TS 版と一致させる。
//! ただし時刻・乱数・JSON の `unknown` のような実行環境依存の入力は
//! 引数注入に寄せ、Windows API には依存しない。
//! TS 版との意図的な差分は各モジュールの冒頭コメントに明記する。

pub mod app_exclude;
pub mod exclude;
pub mod fifo;
pub mod hint;
pub mod history;
pub mod hotkey;
pub mod macro_expand;
pub mod position;
pub mod templates;
