//! pita CLI: コマンドラインインターフェース（担当D）。
//!
//! AIエージェント（りん）やバッチ／AutoHotkey 等の外部ツールから、
//! 履歴・定型文・FIFO/LIFOキューを操作するための入口。
//! 参考にした既存製品の外部制御: クリボーの起動パラメータ（約30種）、
//! Ditto のコマンドラインオプション、CopyQ の CLI。
//! ただし pita は「表示・一時停止・FIFO切替」程度の狭い外部制御に留める方針
//! （docs/foundation-coverage.md）だったものを、エージェント利用のために
//! 履歴・定型文の読み書きまで広げた形。コマンド一覧とJSON形式は
//! `~/workspace/pita-clone/docs/cli.md` に記録してある。
//!
//! # 接続点（main.rs 担当者向け）
//!
//! `main.rs` は別担当が編集中のため、ここでは触らない。接続は次の形を想定する:
//!
//! ```ignore
//! fn main() {
//!     let args: Vec<String> = std::env::args().skip(1).collect();
//!     if pita_native_win32::cli::is_cli_invocation(&args) {
//!         std::process::exit(pita_native_win32::cli::run_cli(&args));
//!     }
//!     // …従来の GUI 起動（--autostart 等は GUI 側で処理）…
//! }
//! ```
//!
//! TODO(main接続): release ビルドは `#![cfg_attr(not(debug_assertions),
//! windows_subsystem = "windows")]` でコンソールを持たないため、このままでは
//! CLI の標準出力がターミナルに出ない。接続時に次のどちらかが必要:
//!   1. CLI 判定が真のとき `AttachConsole(ATTACH_PARENT_PROCESS)` して
//!      標準ハンドルを付け直す（単一 exe のまま。クリボー/Ditto 方式に近い）。
//!   2. コンソールサブシステムの別 exe（`pita-cli.exe`）を分ける。
//! GUI 常駐との同期は `crate::sync`（世代番号サイドカー＋ファイルスタンプ＋
//! 三方マージ）で行う。CLI の保存は `save_history_merged` 経由で、実行中に
//! GUI が保存していても上書きせずマージする。
//!
//! # データの置き場所
//!
//! - 履歴・定型文: [`crate::storage`] 経由で GUI と同じ
//!   `%APPDATA%\com.ksshmyr.pita\history.dpapi`（Windows では DPAPI 暗号化、
//!   Tauri版と同形式）。`--data <path>` / 環境変数 `PITA_DATA_FILE` で
//!   履歴ファイルのパスを差し替えられる（テスト・エージェントの隔離用）。
//!   非 Windows では DPAPI が無いため素通し（開発・テスト用。実運用は Windows）。
//! - 一時停止・除外パターンは GUI と共有する `settings.json`
//!   （`crate::settings`）が唯一の真実。`pause`/`resume` はそこへ書き、
//!   `add` の除外判定もユーザー除外パターンを含めて行う。
//! - CLI 固有の状態（FIFO/LIFOキュー）だけ履歴ファイルと同じフォルダの
//!   `cli-state.json`（`--data` 指定時は `<履歴パス>.cli-state.json`）。
//!   旧 cli-state.json の `paused` は settings.json が無い場合の移行値として読む。
//!
//! # 出力と終了コード
//!
//! - `--json` 指定時は成功・失敗とも標準出力へ JSON を1つだけ出す
//!   （エージェントがそのままパースできる形）。既定は人間可読テキストで、
//!   エラーは標準エラーへ出す。
//! - 終了コード: `0` 成功（secret除外・一時停止中で記録しなかった場合も含む。
//!   その旨は出力の `added:false` 等で返す）、`1` 実行時エラー
//!   （対象が無い、キューが空、入出力エラー等）、`2` 使い方エラー
//!   （未知のコマンド／フラグ、引数不足・不正）。

use std::io::Read;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::core::exclude::check_excluded;
use crate::core::fifo::{FifoQueue, QueueMode};
use crate::core::history::{
    add_to_history, remove_from_history, search_history, sort_history, HistoryItem, SortMode,
    DISPLAY_LIMIT,
};
use crate::core::templates::{
    create_snippet, decode_csv_bytes, import_templates, parse_templates_csv, templates_to_csv,
    SnippetDraft,
};
use crate::settings::Settings;
use crate::storage;
use crate::sync;

/// 終了コード: 成功。
pub const EXIT_OK: i32 = 0;
/// 終了コード: 実行時エラー（対象が無い、キューが空、入出力エラー等）。
pub const EXIT_ERROR: i32 = 1;
/// 終了コード: 使い方エラー（未知のコマンド／フラグ、引数不足・不正）。
pub const EXIT_USAGE: i32 = 2;

fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// データ層: 履歴は storage（GUIと共有）、CLI固有状態はサイドカーファイル
// ---------------------------------------------------------------------------

/// CLI 固有の状態。履歴ファイル（GUIと共有する形式）には入れられないものを置く。
#[derive(Clone, Debug, Default)]
struct CliState {
    paused: bool,
    queue: Option<FifoQueue>,
    /// settings.json の読み取り値（除外パターン判定用）。
    settings: Settings,
}

struct Paths {
    history: PathBuf,
    state: PathBuf,
    settings: PathBuf,
}

fn resolve_paths(data_override: Option<PathBuf>) -> Result<Paths, CliError> {
    let override_path = data_override.or_else(|| {
        std::env::var("PITA_DATA_FILE")
            .ok()
            .filter(|path| !path.trim().is_empty())
            .map(PathBuf::from)
    });
    match override_path {
        Some(history) => {
            let mut state = history.clone().into_os_string();
            state.push(".cli-state.json");
            let mut settings = history.clone().into_os_string();
            settings.push(".settings.json");
            Ok(Paths {
                history,
                state: PathBuf::from(state),
                settings: PathBuf::from(settings),
            })
        }
        None => {
            let history = storage::history_file_path().map_err(|e| {
                CliError::error("io_error", format!("保存先を決められません: {e}"))
            })?;
            let state = history
                .parent()
                .map(|dir| dir.join("cli-state.json"))
                .unwrap_or_else(|| PathBuf::from("cli-state.json"));
            let settings = crate::settings::settings_file_path().unwrap_or_else(|_| {
                history
                    .parent()
                    .map(|dir| dir.join(crate::settings::SETTINGS_FILE_NAME))
                    .unwrap_or_else(|| PathBuf::from(crate::settings::SETTINGS_FILE_NAME))
            });
            Ok(Paths { history, state, settings })
        }
    }
}

/// Windows では DPAPI、それ以外では素通し（開発・テスト用）。
/// 暗号化に失敗したら平文へ落とさずエラーにする（storage の方針と同じ）。
#[cfg(windows)]
fn protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    storage::dpapi_protect(plaintext)
}
#[cfg(not(windows))]
fn protect(plaintext: &[u8]) -> Result<Vec<u8>, String> {
    Ok(plaintext.to_vec())
}
#[cfg(windows)]
fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    storage::dpapi_unprotect(data)
}
#[cfg(not(windows))]
fn unprotect(data: &[u8]) -> Result<Vec<u8>, String> {
    Ok(data.to_vec())
}

fn load_history(paths: &Paths) -> Result<sync::SyncedLoad, CliError> {
    sync::load_history_synced(&paths.history, protect, unprotect).map_err(|e| {
        CliError::error(
            "store_error",
            format!(
                "履歴を読めません（{}）: {e}。上書きせずに止めます",
                paths.history.display()
            ),
        )
    })
}

/// GUI と競合しても上書きしない保存（sync の三方マージ経由）。
fn save_history(
    paths: &Paths,
    base: &[HistoryItem],
    base_stamp: Option<&sync::FileStamp>,
    items: &[HistoryItem],
) -> Result<(), CliError> {
    sync::save_history_merged(
        &paths.history,
        base,
        base_stamp,
        items,
        sync::WRITER_CLI,
        protect,
        unprotect,
    )
    .map(|_| ())
    .map_err(|e| {
        CliError::error(
            "io_error",
            format!("履歴を保存できません（{}）: {e}", paths.history.display()),
        )
    })
}

fn load_state(paths: &Paths) -> Result<CliState, CliError> {
    let text = match std::fs::read_to_string(&paths.state) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let settings = load_settings(paths);
            return Ok(CliState {
                paused: settings.paused,
                queue: None,
                settings,
            });
        }
        Err(e) => {
            return Err(CliError::error(
                "io_error",
                format!("CLI状態を読めません（{}）: {e}", paths.state.display()),
            ))
        }
    };
    let value: Value = serde_json::from_str(&text).map_err(|e| {
        CliError::error(
            "store_error",
            format!(
                "CLI状態ファイルが壊れています（{}）: {e}。上書きせずに止めます",
                paths.state.display()
            ),
        )
    })?;
    let queue = value.get("queue").and_then(|q| {
        let mode = match q.get("mode")?.as_str()? {
            "fifo" => QueueMode::Fifo,
            "lifo" => QueueMode::Lifo,
            _ => return None,
        };
        let items: Vec<HistoryItem> =
            serde_json::from_value(q.get("items")?.clone()).ok()?;
        let index = q
            .get("index")
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .min(items.len() as u64) as usize;
        Some(FifoQueue { items, index, mode })
    });
    let legacy_paused = value.get("paused").and_then(Value::as_bool).unwrap_or(false);
    let mut settings = load_settings(paths);
    // settings.json があればそちらが真実。無ければ旧 cli-state の値を移行値にする
    let paused = if paths.settings.exists() {
        settings.paused
    } else {
        settings.paused = legacy_paused;
        legacy_paused
    };
    Ok(CliState { paused, queue, settings })
}

fn load_settings(paths: &Paths) -> Settings {
    // 壊れている場合は既定値（保存時に .corrupt.bak へ退避される）
    Settings::load_from(&paths.settings)
}

fn save_state(paths: &Paths, state: &CliState) -> Result<(), CliError> {
    // 一時停止は settings.json へ（GUI と共有）。他の設定項目は
    // 現在のファイル内容を読み直してから paused だけ差し替える
    // （GUI が並行して変えた項目を巻き戻さないため）。
    let mut settings = load_settings(paths);
    if settings.paused != state.paused || !paths.settings.exists() {
        settings.paused = state.paused;
        settings.save_to(&paths.settings).map_err(|e| {
            CliError::error(
                "io_error",
                format!("設定を保存できません（{}）: {e}", paths.settings.display()),
            )
        })?;
    }
    if let Some(parent) = paths.state.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                CliError::error(
                    "io_error",
                    format!("保存先フォルダを作れません（{}）: {e}", parent.display()),
                )
            })?;
        }
    }
    let queue = state.queue.as_ref().map(|queue| {
        json!({
            "mode": queue_mode_str(queue.mode),
            "index": queue.index,
            "items": queue.items,
        })
    });
    let body = json!({ "version": 1, "paused": state.paused, "queue": queue });
    storage::atomic_write(&paths.state, body.to_string().as_bytes()).map_err(|e| {
        CliError::error(
            "io_error",
            format!("CLI状態を保存できません（{}）: {e}", paths.state.display()),
        )
    })
}

fn queue_mode_str(mode: QueueMode) -> &'static str {
    match mode {
        QueueMode::Fifo => "fifo",
        QueueMode::Lifo => "lifo",
    }
}

// ---------------------------------------------------------------------------
// 引数解析
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct CliError {
    code: &'static str,
    message: String,
    exit: i32,
}

impl CliError {
    fn error(code: &'static str, message: String) -> CliError {
        CliError { code, message, exit: EXIT_ERROR }
    }
    fn usage(message: String) -> CliError {
        CliError { code: "usage", message, exit: EXIT_USAGE }
    }
}

#[derive(Debug, PartialEq)]
enum QueueAction {
    Start { ids: Vec<String> },
    Status,
    Next,
    Undo,
    Stop,
}

#[derive(Debug, PartialEq)]
enum Command {
    Help,
    Version,
    Status,
    Pause,
    Resume,
    List { limit: usize },
    Search { query: String, limit: usize },
    Get { id: String },
    Add { text: Option<String>, stdin: bool, force: bool },
    Delete { id: String },
    Clear { all: bool },
    TemplatesList { group: Option<String>, limit: usize },
    TemplatesGet { id: String },
    TemplatesAdd {
        group: Option<String>,
        note: Option<String>,
        text: Option<String>,
        stdin: bool,
    },
    TemplatesDelete { id: String },
    TemplatesImport { path: String },
    TemplatesExport { path: Option<String> },
    Queue { mode: QueueMode, action: QueueAction },
    Autostart { action: AutostartAction },
    Update { action: UpdateAction },
}

#[derive(Debug, PartialEq)]
enum AutostartAction {
    Status,
    Enable,
    Disable,
}

#[derive(Debug, PartialEq)]
enum UpdateAction {
    Status,
    Check,
    Download,
    Rollback,
}

impl Command {
    /// `--json` 出力の `"command"` に入れる名前。
    fn name(&self) -> &'static str {
        match self {
            Command::Help => "help",
            Command::Version => "version",
            Command::Status => "status",
            Command::Pause => "pause",
            Command::Resume => "resume",
            Command::List { .. } => "list",
            Command::Search { .. } => "search",
            Command::Get { .. } => "get",
            Command::Add { .. } => "add",
            Command::Delete { .. } => "delete",
            Command::Clear { .. } => "clear",
            Command::TemplatesList { .. } => "templates list",
            Command::TemplatesGet { .. } => "templates get",
            Command::TemplatesAdd { .. } => "templates add",
            Command::TemplatesDelete { .. } => "templates delete",
            Command::TemplatesImport { .. } => "templates import",
            Command::TemplatesExport { .. } => "templates export",
            Command::Autostart { action } => match action {
                AutostartAction::Status => "autostart status",
                AutostartAction::Enable => "autostart enable",
                AutostartAction::Disable => "autostart disable",
            },
            Command::Update { action } => match action {
                UpdateAction::Status => "update status",
                UpdateAction::Check => "update check",
                UpdateAction::Download => "update download",
                UpdateAction::Rollback => "update rollback",
            },
            Command::Queue { mode, action } => match (mode, action) {
                (QueueMode::Fifo, QueueAction::Start { .. }) => "fifo start",
                (QueueMode::Fifo, QueueAction::Status) => "fifo status",
                (QueueMode::Fifo, QueueAction::Next) => "fifo next",
                (QueueMode::Fifo, QueueAction::Undo) => "fifo undo",
                (QueueMode::Fifo, QueueAction::Stop) => "fifo stop",
                (QueueMode::Lifo, QueueAction::Start { .. }) => "lifo start",
                (QueueMode::Lifo, QueueAction::Status) => "lifo status",
                (QueueMode::Lifo, QueueAction::Next) => "lifo next",
                (QueueMode::Lifo, QueueAction::Undo) => "lifo undo",
                (QueueMode::Lifo, QueueAction::Stop) => "lifo stop",
            },
        }
    }
    fn needs_stdin(&self) -> bool {
        match self {
            Command::Add { stdin, text, .. } => *stdin || text.as_deref() == Some("-"),
            Command::TemplatesAdd { stdin, text, .. } => {
                *stdin || text.as_deref() == Some("-")
            }
            Command::TemplatesImport { path } => path == "-",
            _ => false,
        }
    }
}

#[derive(Debug)]
struct Parsed {
    json: bool,
    data: Option<PathBuf>,
    command: Command,
}

/// 既知のコマンド名か（main 側の CLI/GUI 振り分け用）。
const COMMAND_NAMES: [&str; 18] = [
    "list",
    "ls",
    "search",
    "get",
    "add",
    "delete",
    "rm",
    "clear",
    "history",
    "templates",
    "template",
    "fifo",
    "lifo",
    "pause",
    "resume",
    "status",
    "autostart",
    "update",
];

/// 引数が CLI 呼び出しかどうか。main 側はこれが真のとき [`run_cli`] へ渡し、
/// 偽のとき（引数なし、`--autostart` 等）GUI を起動する想定。
/// `--json` / `--data` 等の全体フラグが先に来ても判定できるよう走査する。
pub fn is_cli_invocation(args: &[String]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--json" => i += 1,
            "--data" => i += 2,
            "--help" | "-h" | "help" | "--version" | "-V" | "version" => return true,
            _ if arg.starts_with("--data=") => i += 1,
            _ => return COMMAND_NAMES.contains(&arg),
        }
    }
    false
}

/// 全体フラグ（`--json` / `--data` / `--help` / `--version`）を取り除き、
/// 残りをコマンドとして解釈する。全体フラグは `--` より前ならどこにあってもよい。
fn parse_args(args: &[String]) -> Result<Parsed, CliError> {
    let mut json = false;
    let mut data: Option<PathBuf> = None;
    let mut help = false;
    let mut version_flag = false;
    let mut rest: Vec<String> = Vec::new();
    let mut i = 0;
    let mut after_separator = false;
    while i < args.len() {
        let arg = &args[i];
        if after_separator {
            rest.push(arg.clone());
            i += 1;
            continue;
        }
        match arg.as_str() {
            "--" => {
                after_separator = true;
                rest.push(arg.clone());
                i += 1;
            }
            "--json" => {
                json = true;
                i += 1;
            }
            "--help" | "-h" => {
                help = true;
                i += 1;
            }
            "--version" | "-V" => {
                version_flag = true;
                i += 1;
            }
            "--data" => {
                let value = args.get(i + 1).ok_or_else(|| {
                    CliError::usage("--data にはパスが必要です".to_string())
                })?;
                data = Some(PathBuf::from(value));
                i += 2;
            }
            _ if arg.starts_with("--data=") => {
                data = Some(PathBuf::from(&arg["--data=".len()..]));
                i += 1;
            }
            _ => {
                rest.push(arg.clone());
                i += 1;
            }
        }
    }
    if help || rest.first().map(|s| s.as_str()) == Some("help") {
        return Ok(Parsed { json, data, command: Command::Help });
    }
    if version_flag || rest.first().map(|s| s.as_str()) == Some("version") {
        return Ok(Parsed { json, data, command: Command::Version });
    }
    if rest.is_empty() {
        return Err(CliError::usage(
            "コマンドが指定されていません。`pita help` で一覧を見られます".to_string(),
        ));
    }
    let command = parse_command(&rest)?;
    Ok(Parsed { json, data, command })
}

/// コマンド固有フラグと位置引数を分ける小さな道具。
struct ArgReader {
    args: Vec<String>,
    pos: usize,
    after_separator: bool,
}

impl ArgReader {
    fn new(args: &[String]) -> ArgReader {
        ArgReader { args: args.to_vec(), pos: 0, after_separator: false }
    }
    /// 次のトークン。`--` 自体は読み飛ばし、以降は全て位置引数として返す。
    fn next(&mut self) -> Option<String> {
        while self.pos < self.args.len() {
            let arg = self.args[self.pos].clone();
            self.pos += 1;
            if arg == "--" && !self.after_separator {
                self.after_separator = true;
                continue;
            }
            return Some(arg);
        }
        None
    }
    fn is_flag(&self, token: &str) -> bool {
        // フラグは `--英小文字-` の形だけ。`- [ ] todo` や秘密鍵ヘッダ
        // （`-----BEGIN …`）のような `-` 始まりの本文を位置引数として
        // 受け付けるため。本文が `--force` 等と衝突する場合は `--` の後に置く。
        if self.after_separator || !token.starts_with("--") {
            return false;
        }
        let name = token[2..].split('=').next().unwrap_or("");
        !name.is_empty()
            && name.chars().next().map(|c| c.is_ascii_lowercase()).unwrap_or(false)
            && name.chars().all(|c| c.is_ascii_lowercase() || c == '-')
    }
    /// フラグの値（`--flag value` / `--flag=value` の両対応）。
    fn flag_value(&mut self, token: &str, name: &str) -> Result<String, CliError> {
        if let Some(value) = token.strip_prefix(&format!("{name}=")) {
            return Ok(value.to_string());
        }
        self.next()
            .ok_or_else(|| CliError::usage(format!("{name} には値が必要です")))
    }
    fn collect_positionals(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(token) = self.next() {
            out.push(token);
        }
        out
    }
}

fn parse_limit(reader: &mut ArgReader, token: &str) -> Result<usize, CliError> {
    let value = reader.flag_value(token, "--limit")?;
    value
        .parse::<usize>()
        .map_err(|_| CliError::usage(format!("--limit は0以上の整数で指定してください: {value}")))
}

fn expect_no_args(reader: &mut ArgReader, command: &str) -> Result<(), CliError> {
    match reader.next() {
        None => Ok(()),
        Some(extra) => Err(CliError::usage(format!(
            "{command} に余分な引数があります: {extra}"
        ))),
    }
}

fn expect_one_arg(reader: &mut ArgReader, command: &str, what: &str) -> Result<String, CliError> {
    let value = reader
        .next()
        .ok_or_else(|| CliError::usage(format!("{command} には{what}が必要です")))?;
    expect_no_args(reader, command)?;
    Ok(value)
}

fn parse_command(args: &[String]) -> Result<Command, CliError> {
    let head = args[0].as_str();
    let tail = &args[1..];
    match head {
        // `history` 前置詞は任意（`pita history list` と `pita list` は同じ）
        "history" => {
            if tail.is_empty() {
                return Err(CliError::usage(
                    "history の後に list / search / get / add / delete / clear が必要です"
                        .to_string(),
                ));
            }
            parse_command(tail)
        }
        "list" | "ls" => {
            let mut reader = ArgReader::new(tail);
            let mut limit = DISPLAY_LIMIT;
            while let Some(token) = reader.next() {
                if token == "--limit" || token.starts_with("--limit=") {
                    limit = parse_limit(&mut reader, &token)?;
                } else {
                    return Err(CliError::usage(format!("list の不明な引数です: {token}")));
                }
            }
            Ok(Command::List { limit })
        }
        "search" => {
            let mut reader = ArgReader::new(tail);
            let mut limit = DISPLAY_LIMIT;
            let mut words = Vec::new();
            while let Some(token) = reader.next() {
                if !reader.is_flag(&token) {
                    words.push(token);
                } else if token == "--limit" || token.starts_with("--limit=") {
                    limit = parse_limit(&mut reader, &token)?;
                } else {
                    return Err(CliError::usage(format!(
                        "search の不明なフラグです: {token}（検索語が -- で始まる場合は -- の後に置いてください）"
                    )));
                }
            }
            if words.is_empty() {
                return Err(CliError::usage("search には検索語が必要です".to_string()));
            }
            Ok(Command::Search { query: words.join(" "), limit })
        }
        "get" => {
            let mut reader = ArgReader::new(tail);
            Ok(Command::Get { id: expect_one_arg(&mut reader, "get", "id")? })
        }
        "add" => {
            let mut reader = ArgReader::new(tail);
            let mut stdin = false;
            let mut force = false;
            let mut words = Vec::new();
            while let Some(token) = reader.next() {
                if !reader.is_flag(&token) {
                    words.push(token);
                } else if token == "--stdin" {
                    stdin = true;
                } else if token == "--force" {
                    force = true;
                } else {
                    return Err(CliError::usage(format!(
                        "add の不明なフラグです: {token}（本文が -- で始まる場合は -- の後に置いてください）"
                    )));
                }
            }
            if stdin && !words.is_empty() {
                return Err(CliError::usage(
                    "add の本文と --stdin は同時に指定できません".to_string(),
                ));
            }
            if !stdin && words.is_empty() {
                return Err(CliError::usage(
                    "add には本文が必要です（標準入力から読む場合は --stdin）".to_string(),
                ));
            }
            Ok(Command::Add {
                text: if words.is_empty() { None } else { Some(words.join(" ")) },
                stdin,
                force,
            })
        }
        "delete" | "rm" => {
            let mut reader = ArgReader::new(tail);
            Ok(Command::Delete {
                id: expect_one_arg(&mut reader, "delete", "id")?,
            })
        }
        "clear" => {
            let mut reader = ArgReader::new(tail);
            let mut all = false;
            while let Some(token) = reader.next() {
                if token == "--all" {
                    all = true;
                } else {
                    return Err(CliError::usage(format!("clear の不明な引数です: {token}")));
                }
            }
            Ok(Command::Clear { all })
        }
        "templates" | "template" => parse_templates(tail),
        "fifo" => parse_queue(QueueMode::Fifo, tail),
        "lifo" => parse_queue(QueueMode::Lifo, tail),
        "pause" => {
            let mut reader = ArgReader::new(tail);
            expect_no_args(&mut reader, "pause")?;
            Ok(Command::Pause)
        }
        "resume" => {
            let mut reader = ArgReader::new(tail);
            expect_no_args(&mut reader, "resume")?;
            Ok(Command::Resume)
        }
        "status" => {
            let mut reader = ArgReader::new(tail);
            expect_no_args(&mut reader, "status")?;
            Ok(Command::Status)
        }
        "autostart" => {
            let mut reader = ArgReader::new(tail);
            let action = match reader.next().as_deref() {
                None | Some("status") => AutostartAction::Status,
                Some("enable") => AutostartAction::Enable,
                Some("disable") => AutostartAction::Disable,
                Some(other) => {
                    return Err(CliError::usage(format!(
                        "autostart の不明な引数です: {other}（status / enable / disable）"
                    )));
                }
            };
            expect_no_args(&mut reader, "autostart")?;
            Ok(Command::Autostart { action })
        }
        "update" => {
            let mut reader = ArgReader::new(tail);
            let action = match reader.next().as_deref() {
                None | Some("status") => UpdateAction::Status,
                Some("check") => UpdateAction::Check,
                Some("download") => UpdateAction::Download,
                Some("rollback") => UpdateAction::Rollback,
                Some(other) => {
                    return Err(CliError::usage(format!(
                        "update の不明な引数です: {other}（status / check / download / rollback）"
                    )));
                }
            };
            expect_no_args(&mut reader, "update")?;
            Ok(Command::Update { action })
        }
        other => Err(CliError::usage(format!(
            "不明なコマンドです: {other}。`pita help` で一覧を見られます"
        ))),
    }
}

fn parse_templates(args: &[String]) -> Result<Command, CliError> {
    let Some(head) = args.first().map(|s| s.as_str()) else {
        return Err(CliError::usage(
            "templates の後に list / get / add / delete / import / export が必要です"
                .to_string(),
        ));
    };
    let tail = &args[1..];
    match head {
        "list" | "ls" => {
            let mut reader = ArgReader::new(tail);
            let mut group = None;
            let mut limit = DISPLAY_LIMIT;
            while let Some(token) = reader.next() {
                if token == "--group" || token.starts_with("--group=") {
                    group = Some(reader.flag_value(&token, "--group")?);
                } else if token == "--limit" || token.starts_with("--limit=") {
                    limit = parse_limit(&mut reader, &token)?;
                } else {
                    return Err(CliError::usage(format!(
                        "templates list の不明な引数です: {token}"
                    )));
                }
            }
            Ok(Command::TemplatesList { group, limit })
        }
        "get" => {
            let mut reader = ArgReader::new(tail);
            Ok(Command::TemplatesGet {
                id: expect_one_arg(&mut reader, "templates get", "id")?,
            })
        }
        "add" => {
            let mut reader = ArgReader::new(tail);
            let mut group = None;
            let mut note = None;
            let mut stdin = false;
            let mut words = Vec::new();
            while let Some(token) = reader.next() {
                if !reader.is_flag(&token) {
                    words.push(token);
                } else if token == "--group" || token.starts_with("--group=") {
                    group = Some(reader.flag_value(&token, "--group")?);
                } else if token == "--note" || token.starts_with("--note=") {
                    note = Some(reader.flag_value(&token, "--note")?);
                } else if token == "--stdin" {
                    stdin = true;
                } else {
                    return Err(CliError::usage(format!(
                        "templates add の不明なフラグです: {token}（本文が -- で始まる場合は -- の後に置いてください）"
                    )));
                }
            }
            if stdin && !words.is_empty() {
                return Err(CliError::usage(
                    "templates add の本文と --stdin は同時に指定できません".to_string(),
                ));
            }
            if !stdin && words.is_empty() {
                return Err(CliError::usage(
                    "templates add には本文が必要です（標準入力から読む場合は --stdin）"
                        .to_string(),
                ));
            }
            Ok(Command::TemplatesAdd {
                group,
                note,
                text: if words.is_empty() { None } else { Some(words.join(" ")) },
                stdin,
            })
        }
        "delete" | "rm" => {
            let mut reader = ArgReader::new(tail);
            Ok(Command::TemplatesDelete {
                id: expect_one_arg(&mut reader, "templates delete", "id")?,
            })
        }
        "import" => {
            let mut reader = ArgReader::new(tail);
            Ok(Command::TemplatesImport {
                path: expect_one_arg(&mut reader, "templates import", "CSVファイルのパス（- で標準入力）")?,
            })
        }
        "export" => {
            let mut reader = ArgReader::new(tail);
            let path = reader.next();
            if path.is_some() {
                expect_no_args(&mut reader, "templates export")?;
            }
            Ok(Command::TemplatesExport {
                path: path.filter(|p| p != "-"),
            })
        }
        other => Err(CliError::usage(format!(
            "templates の不明なサブコマンドです: {other}（list / get / add / delete / import / export）"
        ))),
    }
}

fn parse_queue(mode: QueueMode, args: &[String]) -> Result<Command, CliError> {
    let name = queue_mode_str(mode);
    let Some(head) = args.first().map(|s| s.as_str()) else {
        return Err(CliError::usage(format!(
            "{name} の後に start / status / next / undo / stop が必要です"
        )));
    };
    let tail = &args[1..];
    let action = match head {
        "start" => {
            let mut reader = ArgReader::new(tail);
            QueueAction::Start { ids: reader.collect_positionals() }
        }
        "status" => {
            let mut reader = ArgReader::new(tail);
            expect_no_args(&mut reader, &format!("{name} status"))?;
            QueueAction::Status
        }
        "next" => {
            let mut reader = ArgReader::new(tail);
            expect_no_args(&mut reader, &format!("{name} next"))?;
            QueueAction::Next
        }
        "undo" => {
            let mut reader = ArgReader::new(tail);
            expect_no_args(&mut reader, &format!("{name} undo"))?;
            QueueAction::Undo
        }
        "stop" => {
            let mut reader = ArgReader::new(tail);
            expect_no_args(&mut reader, &format!("{name} stop"))?;
            QueueAction::Stop
        }
        other => {
            return Err(CliError::usage(format!(
                "{name} の不明なサブコマンドです: {other}（start / status / next / undo / stop）"
            )))
        }
    };
    Ok(Command::Queue { mode, action })
}

// ---------------------------------------------------------------------------
// コマンド実行
// ---------------------------------------------------------------------------

/// 実行結果。`run_cli` がこれを標準出力／標準エラーへ出し、終了コードを返す。
#[derive(Debug)]
struct Output {
    code: i32,
    stdout: String,
    stderr: String,
}

/// 成功応答。JSON時は `{"ok":true,"command":…,…}`、人間可読時は `human` を出す。
struct Reply {
    fields: Vec<(&'static str, Value)>,
    human: String,
    save_history: bool,
    save_state: bool,
}

impl Reply {
    fn read_only(fields: Vec<(&'static str, Value)>, human: String) -> Reply {
        Reply { fields, human, save_history: false, save_state: false }
    }
    fn history(fields: Vec<(&'static str, Value)>, human: String) -> Reply {
        Reply { fields, human, save_history: true, save_state: false }
    }
    fn state(fields: Vec<(&'static str, Value)>, human: String) -> Reply {
        Reply { fields, human, save_history: false, save_state: true }
    }
}

/// 履歴項目のJSON表現。画像の data URL は巨大になり得るため含めない
/// （`kind:"image"` と寸法だけを返す。CLIでは画像本文を扱わない）。
fn item_json(item: &HistoryItem) -> Value {
    json!({
        "id": item.id,
        "text": item.text,
        "kind": if item.is_image() { "image" } else { "text" },
        "image_width": item.image_width,
        "image_height": item.image_height,
        "copied_at": item.copied_at,
        "use_count": item.use_count,
        "pinned": item.pinned,
        "group": item.group,
        "note": item.note,
    })
}

fn queue_status_json(queue: &FifoQueue) -> Value {
    json!({
        "mode": queue_mode_str(queue.mode),
        "total": queue.items.len(),
        "index": queue.index,
        "remaining": queue.remaining(),
        "done": queue.done(),
        "next": queue.current().map(item_json),
    })
}

fn preview(item: &HistoryItem) -> String {
    if item.is_image() {
        return format!(
            "画像 {}×{}",
            item.image_width.map(|w| w.to_string()).unwrap_or_else(|| "?".into()),
            item.image_height.map(|h| h.to_string()).unwrap_or_else(|| "?".into())
        );
    }
    let first = item.text.lines().next().unwrap_or("");
    let mut chars = first.chars();
    let head: String = chars.by_ref().take(80).collect();
    if chars.next().is_some() || item.text.contains('\n') {
        format!("{head}…")
    } else {
        head
    }
}

fn item_line(item: &HistoryItem) -> String {
    let mut line = format!("{}\t{}", item.id, preview(item));
    if item.pinned {
        line.push_str(" [定型文]");
    }
    if item.use_count > 1 {
        line.push_str(&format!(" (×{})", item.use_count));
    }
    line
}

fn template_line(item: &HistoryItem) -> String {
    let mut line = format!("{}\t", item.id);
    if let Some(group) = &item.group {
        line.push_str(&format!("[{group}] "));
    }
    if let Some(note) = &item.note {
        line.push_str(&format!("{note}: "));
    }
    line.push_str(&preview(item));
    line
}

fn queue_status_human(queue: &FifoQueue) -> String {
    let mut lines = vec![format!(
        "{}: {}/{} 件貼り済み、残り {} 件",
        queue_mode_str(queue.mode).to_uppercase(),
        queue.index,
        queue.items.len(),
        queue.remaining()
    )];
    if let Some(next) = queue.current() {
        lines.push(format!("次: {}", preview(next)));
    }
    lines.join("\n")
}

fn take_limit<T>(items: Vec<T>, limit: usize) -> Vec<T> {
    if limit == 0 {
        items
    } else {
        items.into_iter().take(limit).collect()
    }
}

fn items_reply(items: Vec<HistoryItem>, total: usize, empty_human: String) -> Reply {
    let human = if items.is_empty() {
        empty_human
    } else {
        items.iter().map(item_line).collect::<Vec<_>>().join("\n")
    };
    Reply::read_only(
        vec![
            ("count", json!(items.len())),
            ("total", json!(total)),
            (
                "items",
                Value::Array(items.iter().map(item_json).collect()),
            ),
        ],
        human,
    )
}

fn execute(parsed: &Parsed, stdin_text: &str) -> Result<Reply, CliError> {
    match &parsed.command {
        Command::Help => {
            return Ok(Reply::read_only(
                vec![("help", json!(HELP))],
                HELP.trim_end().to_string(),
            ));
        }
        Command::Version => {
            return Ok(Reply::read_only(
                vec![("name", json!("pita")), ("version", json!(version()))],
                format!("pita {}", version()),
            ));
        }
        Command::Autostart { action } => {
            // 履歴ファイルには触らない（アンインストール前の解除にも使う）。
            return execute_autostart(action);
        }
        Command::Update { action } => {
            // 履歴ファイルには触らない。適用は GUI の確認ボタンから
            // （常駐中の置き換え・再起動を CLI から勝手に行わない）。
            return execute_update(action);
        }
        _ => {}
    }
    let paths = resolve_paths(parsed.data.clone())?;
    let loaded = load_history(&paths)?;
    let base = loaded.items.clone();
    let base_stamp = loaded.stamp.clone();
    let mut history = loaded.items;
    let mut state = load_state(&paths)?;
    let reply = execute_with(&parsed.command, &paths, &mut history, &mut state, stdin_text)?;
    if reply.save_history {
        save_history(&paths, &base, base_stamp.as_ref(), &history)?;
    }
    if reply.save_state {
        save_state(&paths, &state)?;
    }
    Ok(reply)
}

fn execute_autostart(action: &AutostartAction) -> Result<Reply, CliError> {
    let (enabled, human) = match action {
        AutostartAction::Status => {
            let enabled = crate::settings::autostart_enabled();
            (
                enabled,
                if enabled {
                    "自動起動: 有効（既定）".to_string()
                } else {
                    "自動起動: 無効".to_string()
                },
            )
        }
        AutostartAction::Enable => {
            if !crate::settings::set_autostart(true) {
                return Err(CliError::error(
                    "autostart_error",
                    "自動起動を有効にできませんでした".to_string(),
                ));
            }
            (true, "自動起動を有効にしました".to_string())
        }
        AutostartAction::Disable => {
            if !crate::settings::set_autostart(false) {
                return Err(CliError::error(
                    "autostart_error",
                    "自動起動を無効にできませんでした".to_string(),
                ));
            }
            (false, "自動起動を無効にしました".to_string())
        }
    };
    Ok(Reply::read_only(
        vec![
            ("autostart_enabled", json!(enabled)),
            (
                "autostart_registered",
                json!(crate::settings::autostart_registered()),
            ),
            (
                "autostart_configured",
                json!(crate::settings::autostart_configured()),
            ),
        ],
        human,
    ))
}

fn execute_update(action: &UpdateAction) -> Result<Reply, CliError> {
    use crate::update;
    let dir = storage::app_data_dir()
        .map_err(|e| CliError::error("io_error", format!("保存先を決められません: {e}")))?;
    let pending = update::PendingUpdate::load(&update::pending_path(&dir));
    let pending_json = pending.as_ref().map(|p| {
        json!({
            "version": p.version,
            "kind": match p.kind {
                update::InstallKind::Installer => "installer",
                update::InstallKind::Portable => "portable",
            },
            "staged_path": p.staged_path.display().to_string(),
            "sha256": p.sha256,
            "signature_verified": p.signature_verified,
        })
    });
    match action {
        UpdateAction::Status => {
            let human = match &pending {
                Some(p) => format!(
                    "pita {}（適用待ち: v{}。設定の「更新を適用」で再起動します）",
                    version(),
                    p.version
                ),
                None => format!("pita {}（適用待ちの更新はありません）", version()),
            };
            Ok(Reply::read_only(
                vec![
                    ("version", json!(version())),
                    ("pending_update", pending_json.unwrap_or(Value::Null)),
                    (
                        "signature_verification_configured",
                        json!(update::UPDATE_PUBLIC_KEY.is_some()),
                    ),
                ],
                human,
            ))
        }
        UpdateAction::Check => match update::check_for_update() {
            Some(info) => Ok(Reply::read_only(
                vec![
                    ("version", json!(version())),
                    ("update_available", json!(true)),
                    ("latest_version", json!(info.version)),
                    ("url", json!(info.url)),
                ],
                format!("新しいバージョン v{} があります", info.version),
            )),
            None => Ok(Reply::read_only(
                vec![
                    ("version", json!(version())),
                    ("update_available", json!(false)),
                ],
                "最新版です（または確認できませんでした）".to_string(),
            )),
        },
        UpdateAction::Download => {
            let Some(info) = update::check_for_update() else {
                return Ok(Reply::read_only(
                    vec![("update_available", json!(false))],
                    "最新版です（または確認できませんでした）".to_string(),
                ));
            };
            let pending =
                update::stage_update(&info, update::current_install_kind(), &dir).map_err(|e| {
                    CliError::error("update_error", format!("更新を取得できませんでした: {e}"))
                })?;
            Ok(Reply::read_only(
                vec![
                    ("update_available", json!(true)),
                    ("latest_version", json!(pending.version)),
                    ("staged_path", json!(pending.staged_path.display().to_string())),
                    ("sha256", json!(pending.sha256)),
                    ("signature_verified", json!(pending.signature_verified)),
                ],
                format!(
                    "v{} を取得・検証しました。設定の「更新を適用」で再起動します",
                    pending.version
                ),
            ))
        }
        UpdateAction::Rollback => {
            let current = std::env::current_exe().map_err(|e| {
                CliError::error("io_error", format!("exeの場所が分かりません: {e}"))
            })?;
            update::rollback_portable(&current)
                .map_err(|e| CliError::error("update_error", e))?;
            Ok(Reply::read_only(
                vec![("rolled_back", json!(true))],
                "旧版に戻しました。pita を再起動してください（常駐中なら先に終了してください）"
                    .to_string(),
            ))
        }
    }
}

fn execute_with(
    command: &Command,
    paths: &Paths,
    history: &mut Vec<HistoryItem>,
    state: &mut CliState,
    stdin_text: &str,
) -> Result<Reply, CliError> {
    match command {
        Command::Help
        | Command::Version
        | Command::Autostart { .. }
        | Command::Update { .. } => {
            unreachable!("execute で処理済み")
        }
        Command::Status => {
            let templates = history.iter().filter(|i| i.pinned).count();
            let human = [
                format!("pita {}", version()),
                format!(
                    "監視: {}",
                    if state.paused { "一時停止中" } else { "有効" }
                ),
                format!(
                    "自動起動: {}",
                    if crate::settings::autostart_enabled() {
                        "有効（既定）"
                    } else {
                        "無効"
                    }
                ),
                format!("履歴: {} 件（うち定型文 {} 件）", history.len(), templates),
                match &state.queue {
                    Some(queue) => queue_status_human(queue),
                    None => "キュー: なし".to_string(),
                },
                format!("履歴ファイル: {}", paths.history.display()),
                format!("設定ファイル: {}", paths.settings.display()),
                format!("CLI状態ファイル: {}", paths.state.display()),
            ]
            .join("\n");
            Ok(Reply::read_only(
                vec![
                    ("version", json!(version())),
                    ("paused", json!(state.paused)),
                    ("autostart_enabled", json!(crate::settings::autostart_enabled())),
                    (
                        "autostart_registered",
                        json!(crate::settings::autostart_registered())
                    ),
                    (
                        "autostart_configured",
                        json!(crate::settings::autostart_configured())
                    ),
                    ("history_count", json!(history.len())),
                    ("template_count", json!(templates)),
                    (
                        "queue",
                        state.queue.as_ref().map(queue_status_json).unwrap_or(Value::Null),
                    ),
                    ("history_path", json!(paths.history.display().to_string())),
                    ("settings_path", json!(paths.settings.display().to_string())),
                    ("state_path", json!(paths.state.display().to_string())),
                ],
                human,
            ))
        }
        Command::Pause => {
            state.paused = true;
            Ok(Reply::state(
                vec![("paused", json!(true))],
                "監視を一時停止しました（add は --force なしでは記録されません）".to_string(),
            ))
        }
        Command::Resume => {
            state.paused = false;
            Ok(Reply::state(
                vec![("paused", json!(false))],
                "監視を再開しました".to_string(),
            ))
        }
        Command::List { limit } => {
            // 保存順（新しい順）のまま出す。GUIの「新しい順」は定型文を上位固定
            // するが、CLIでは add 直後の先頭確認等を素直にするため固定しない。
            let total = history.len();
            let items = take_limit(history.clone(), *limit);
            Ok(items_reply(items, total, "履歴は空です".to_string()))
        }
        Command::Search { query, limit } => {
            let found = search_history(history, query);
            let total = found.len();
            let items = take_limit(found, *limit);
            let mut reply = items_reply(
                items,
                total,
                format!("「{query}」に一致する履歴はありません"),
            );
            reply.fields.insert(0, ("query", json!(query)));
            Ok(reply)
        }
        Command::Get { id } => {
            let item = history.iter().find(|item| &item.id == id).ok_or_else(|| {
                CliError::error("not_found", format!("id {id} の履歴がありません"))
            })?;
            let human = if item.is_image() {
                format!("{}（CLIでは画像本文を出せません）", preview(item))
            } else {
                item.text.clone()
            };
            Ok(Reply::read_only(vec![("item", item_json(item))], human))
        }
        Command::Add { text, stdin, force } => {
            let text = resolve_text(text, *stdin, stdin_text);
            add_history(history, state, &text, *force)
        }
        Command::Delete { id } => {
            let result = remove_from_history(history, id);
            if result.removed.is_none() {
                return Err(CliError::error(
                    "not_found",
                    format!("id {id} の履歴がありません"),
                ));
            }
            *history = result.items;
            Ok(Reply::history(
                vec![("deleted", json!(true)), ("id", json!(id))],
                format!("id {id} を削除しました"),
            ))
        }
        Command::Clear { all } => {
            let before = history.len();
            if *all {
                history.clear();
            } else {
                history.retain(|item| item.pinned);
            }
            let cleared = before - history.len();
            let kept = history.len();
            Ok(Reply::history(
                vec![
                    ("cleared", json!(cleared)),
                    ("kept_templates", json!(kept)),
                ],
                if *all {
                    format!("履歴を全て削除しました（{cleared} 件）")
                } else {
                    format!("履歴を削除しました（{cleared} 件、定型文 {kept} 件は保持）")
                },
            ))
        }
        Command::TemplatesList { group, limit } => {
            let all = sort_history(history, SortMode::Snippets);
            let filtered: Vec<HistoryItem> = match group {
                Some(group) => all
                    .into_iter()
                    .filter(|item| item.group.as_deref() == Some(group.as_str()))
                    .collect(),
                None => all,
            };
            let total = filtered.len();
            let items = take_limit(filtered, *limit);
            let human = if items.is_empty() {
                "定型文はありません".to_string()
            } else {
                items.iter().map(template_line).collect::<Vec<_>>().join("\n")
            };
            Ok(Reply::read_only(
                vec![
                    ("count", json!(items.len())),
                    ("total", json!(total)),
                    (
                        "items",
                        Value::Array(items.iter().map(item_json).collect()),
                    ),
                ],
                human,
            ))
        }
        Command::TemplatesGet { id } => {
            let item = history
                .iter()
                .find(|item| &item.id == id && item.pinned)
                .ok_or_else(|| {
                    CliError::error("not_found", format!("id {id} の定型文がありません"))
                })?;
            Ok(Reply::read_only(
                vec![("item", item_json(item))],
                item.text.clone(),
            ))
        }
        Command::TemplatesAdd { group, note, text, stdin } => {
            let text = resolve_text(text, *stdin, stdin_text);
            if text.trim().is_empty() {
                return Err(CliError::error(
                    "empty_text",
                    "定型文の本文が空です".to_string(),
                ));
            }
            // 定型文は意図して登録するものなので secret 除外は適用しない
            // （Tauri版 createSnippet と同じ。履歴への add とは扱いが違う）。
            let updated = history.iter().any(|item| item.text == text && !item.is_image());
            let draft = SnippetDraft {
                group: group.clone(),
                note: note.clone(),
                text: text.clone(),
            };
            *history = create_snippet(history, &draft, now_ms());
            let id = history
                .iter()
                .find(|item| item.text == text && item.pinned)
                .map(|item| item.id.clone())
                .unwrap_or_default();
            Ok(Reply::history(
                vec![
                    ("added", json!(true)),
                    ("updated", json!(updated)),
                    ("id", json!(id)),
                ],
                if updated {
                    format!("定型文を更新しました（id {id}）")
                } else {
                    format!("定型文を追加しました（id {id}）")
                },
            ))
        }
        Command::TemplatesDelete { id } => {
            if !history.iter().any(|item| &item.id == id && item.pinned) {
                return Err(CliError::error(
                    "not_found",
                    format!("id {id} の定型文がありません"),
                ));
            }
            let result = remove_from_history(history, id);
            *history = result.items;
            Ok(Reply::history(
                vec![("deleted", json!(true)), ("id", json!(id))],
                format!("定型文 id {id} を削除しました"),
            ))
        }
        Command::TemplatesImport { path } => {
            let bytes = if path == "-" {
                stdin_text.as_bytes().to_vec()
            } else {
                std::fs::read(path).map_err(|e| {
                    CliError::error(
                        "io_error",
                        format!("CSVファイルを読めません（{path}）: {e}"),
                    )
                })?
            };
            // UTF-8で読めなければ Shift_JIS（クリボー等Windows由来のCSV対策）
            let csv = decode_csv_bytes(&bytes);
            let parsed = parse_templates_csv(&csv);
            let result = import_templates(history, &parsed.rows, now_ms());
            *history = result.items;
            Ok(Reply::history(
                vec![
                    ("added", json!(result.added)),
                    ("updated", json!(result.updated)),
                    ("skipped", json!(parsed.skipped)),
                ],
                format!(
                    "定型文を取り込みました（追加 {} 件、更新 {} 件、飛ばした行 {} 件）",
                    result.added, result.updated, parsed.skipped
                ),
            ))
        }
        Command::TemplatesExport { path } => {
            let csv = templates_to_csv(history);
            let count = history.iter().filter(|i| i.pinned && !i.is_image()).count();
            match path {
                Some(path) => {
                    std::fs::write(path, &csv).map_err(|e| {
                        CliError::error(
                            "io_error",
                            format!("CSVファイルへ書けません（{path}）: {e}"),
                        )
                    })?;
                    Ok(Reply::read_only(
                        vec![("exported", json!(count)), ("path", json!(path))],
                        format!("定型文 {count} 件を書き出しました: {path}"),
                    ))
                }
                None => Ok(Reply::read_only(
                    vec![("exported", json!(count)), ("csv", json!(csv))],
                    // 人間可読モードではCSVそのものを出す（リダイレクト前提）。
                    // 末尾改行は出力側で1つ付けるため、ここでは落としておく。
                    csv.trim_end_matches(['\r', '\n']).to_string(),
                )),
            }
        }
        Command::Queue { mode, action } => execute_queue(history, state, *mode, action),
    }
}

fn resolve_text(text: &Option<String>, stdin: bool, stdin_text: &str) -> String {
    if stdin || text.as_deref() == Some("-") {
        // 末尾の改行1つだけ落とす（echo / パイプの付け足し分。本文中の改行は保つ）
        stdin_text
            .strip_suffix('\n')
            .map(|s| s.strip_suffix('\r').unwrap_or(s))
            .unwrap_or(stdin_text)
            .to_string()
    } else {
        text.clone().unwrap_or_default()
    }
}

/// 履歴への追加。secret除外・一時停止・キュー収集中の扱いをここに集約する。
fn add_history(
    history: &mut Vec<HistoryItem>,
    state: &mut CliState,
    text: &str,
    force: bool,
) -> Result<Reply, CliError> {
    // secret除外は force でも迂回できない（記録しないことが仕様）。
    // ユーザー除外パターンは settings.json（GUI と共有）から読む。
    let patterns = state.settings.exclude_pattern_list();
    let decision = check_excluded(text, &patterns, state.settings.pattern_mode());
    if decision.excluded {
        let reason = decision.reason.map(|r| r.as_str()).unwrap_or("empty");
        return Ok(Reply::read_only(
            vec![
                ("added", json!(false)),
                ("excluded", json!(true)),
                ("reason", json!(reason)),
            ],
            format!("除外しました（{reason}）: 履歴に記録していません"),
        ));
    }
    if state.paused && !force {
        return Ok(Reply::read_only(
            vec![("added", json!(false)), ("paused", json!(true))],
            "一時停止中のため記録していません（記録する場合は --force）".to_string(),
        ));
    }
    // FIFO/LIFO収集中のコピーはキューだけに入れ、履歴には残さない
    // （ユーザーの決定。Tauri版の既定挙動と同じ）。
    if let Some(queue) = state.queue.as_mut() {
        let item = HistoryItem::new_text(
            format!("queue-{}-{}", now_ms(), queue.items.len()),
            text,
            now_ms(),
        );
        queue.append(item);
        let status = queue_status_json(queue);
        let remaining = queue.remaining();
        let mode = queue_mode_str(queue.mode).to_uppercase();
        return Ok(Reply::state(
            vec![
                ("added", json!(false)),
                ("queued", json!(true)),
                ("queue", status),
            ],
            format!("{mode}キューに入れました（残り {remaining} 件、履歴には記録していません）"),
        ));
    }
    let deduplicated = history.iter().any(|item| item.text == text);
    *history = add_to_history(history, text, now_ms());
    let id = history
        .iter()
        .find(|item| item.text == text)
        .map(|item| item.id.clone())
        .unwrap_or_default();
    Ok(Reply::history(
        vec![
            ("added", json!(true)),
            ("deduplicated", json!(deduplicated)),
            ("id", json!(id)),
        ],
        if deduplicated {
            format!("履歴の先頭へ移動しました（id {id}、重複のため新規追加なし）")
        } else {
            format!("履歴に追加しました（id {id}）")
        },
    ))
}

fn execute_queue(
    history: &[HistoryItem],
    state: &mut CliState,
    mode: QueueMode,
    action: &QueueAction,
) -> Result<Reply, CliError> {
    let name = queue_mode_str(mode);
    match action {
        QueueAction::Start { ids } => {
            // id 指定時は「指定順＝コピーした順」とみなす。
            // FIFOはその順に貼り、LIFOは逆順に貼る。
            // （core の FifoQueue::start は履歴順から作るGUI向けのため、ここでは
            //   指定順を保つ形で直接組み立てる）
            let mut items: Vec<HistoryItem> = Vec::new();
            for id in ids {
                let item = history.iter().find(|item| &item.id == id).ok_or_else(|| {
                    CliError::error("not_found", format!("id {id} の履歴がありません"))
                })?;
                items.push(item.clone());
            }
            if mode == QueueMode::Lifo {
                items.reverse();
            }
            let replaced = state.queue.as_ref().map(|q| queue_mode_str(q.mode));
            let queue = FifoQueue { items, index: 0, mode };
            let status = queue_status_json(&queue);
            let human = format!(
                "{}を開始しました（{} 件）{}",
                name.to_uppercase(),
                queue.items.len(),
                if queue.items.is_empty() {
                    "。add で集めてください"
                } else {
                    ""
                }
            );
            state.queue = Some(queue);
            Ok(Reply::state(
                vec![
                    ("started", json!(true)),
                    ("replaced", json!(replaced)),
                    ("queue", status),
                ],
                human,
            ))
        }
        QueueAction::Status => match &state.queue {
            // 状態確認は読み取り専用なので、モードが違っても実態を返す。
            Some(queue) => Ok(Reply::read_only(
                vec![("queue", queue_status_json(queue))],
                queue_status_human(queue),
            )),
            None => Ok(Reply::read_only(
                vec![("queue", Value::Null)],
                "キューは開始されていません".to_string(),
            )),
        },
        QueueAction::Next | QueueAction::Undo | QueueAction::Stop => {
            let queue = state.queue.as_mut().ok_or_else(|| {
                CliError::error(
                    "no_queue",
                    format!("{name}キューは開始されていません（{name} start で開始）"),
                )
            })?;
            if queue.mode != mode {
                return Err(CliError::error(
                    "wrong_mode",
                    format!(
                        "現在は{}キューが進行中です。{} ではなく {} で操作してください",
                        queue_mode_str(queue.mode),
                        name,
                        queue_mode_str(queue.mode)
                    ),
                ));
            }
            match action {
                QueueAction::Next => {
                    let Some(item) = queue.current().cloned() else {
                        return Err(CliError::error(
                            "queue_empty",
                            format!(
                                "{}キューは完了しています（{name} stop で終了）",
                                name.to_uppercase()
                            ),
                        ));
                    };
                    queue.advance();
                    let status = queue_status_json(queue);
                    Ok(Reply::state(
                        vec![("item", item_json(&item)), ("queue", status)],
                        // 人間可読モードでは本文だけを出す（パイプでそのまま使える形）
                        item.text.clone(),
                    ))
                }
                QueueAction::Undo => {
                    if queue.index == 0 {
                        return Err(CliError::error(
                            "nothing_to_undo",
                            "まだ1件も進んでいないため戻せません".to_string(),
                        ));
                    }
                    queue.undo();
                    let item = queue.current().cloned();
                    let status = queue_status_json(queue);
                    Ok(Reply::state(
                        vec![
                            (
                                "item",
                                item.as_ref().map(item_json).unwrap_or(Value::Null),
                            ),
                            ("queue", status),
                        ],
                        format!(
                            "1件戻しました。次: {}",
                            item.as_ref().map(preview).unwrap_or_default()
                        ),
                    ))
                }
                QueueAction::Stop => {
                    let discarded = queue.remaining();
                    state.queue = None;
                    Ok(Reply::state(
                        vec![
                            ("stopped", json!(true)),
                            ("discarded", json!(discarded)),
                        ],
                        format!(
                            "{}を終了しました（残り {discarded} 件を破棄）",
                            name.to_uppercase()
                        ),
                    ))
                }
                _ => unreachable!(),
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

const HELP: &str = "\
pita CLI — クリップボード履歴・定型文・FIFO/LIFOキューの外部制御

使い方: pita [--json] [--data <path>] <コマンド> [引数]
  --json          結果をJSONで出す（成功・失敗とも標準出力へ1つ）
  --data <path>   履歴ファイルのパス（既定は環境変数 PITA_DATA_FILE、
                  無ければ %APPDATA%\\com.ksshmyr.pita\\history.dpapi）

履歴:
  list [--limit N]              新しい順に一覧（既定25件、0で全件）
  search <語...> [--limit N]    空白区切りAND検索（本文・メモ・グループ）
  get <id>                      本文をそのまま出す
  add <本文...>                 追加（--stdin で標準入力、--force で一時停止中も記録）
                                secretらしい文字列は記録せず、その旨を返す
  delete <id>                   削除
  clear [--all]                 履歴を消す（定型文は保持。--all で定型文も消す）

定型文:
  templates list [--group 名] [--limit N]
  templates get <id>
  templates add [--group 名] [--note メモ] <本文...>   （--stdin 可）
  templates delete <id>
  templates import <CSVパス|->  グループ,メモ,本文 のCSVを取り込む
  templates export [CSVパス]    省略時は標準出力へCSVを出す

FIFO/LIFO連続貼り付け（lifo も同じ形）:
  fifo start [id...]   開始。id指定時はその順に貼る（lifoは逆順）。
                       id無しは収集モードで、以降の add がキューだけに入る
  fifo status          状態（残り件数・次に貼るもの）
  fifo next            次の1件を出して進める
  fifo undo            1件戻す
  fifo stop            終了（残りは破棄）

その他:
  pause / resume       監視の一時停止・再開（add は一時停止中は記録しない）
  autostart [status|enable|disable]
                       Windows起動時の自動起動（既定で有効。ポータブル版を
                       消す前は disable で登録を解除する）
  update [status|check|download|rollback]
                       自動更新。check で新版確認、download で取得・検証して
                       適用待ちにし、適用は設定画面の「更新を適用」から。
                       rollback はポータブル版を旧版 (.old.exe) へ戻す
  status               全体の状態
  version              バージョン
  help                 この一覧

終了コード: 0 成功 / 1 実行時エラー（対象が無い等）/ 2 使い方エラー
";

/// 引数（プログラム名を除く）を受けて CLI を実行し、終了コードを返す。
/// 標準入力が必要なコマンド（`--stdin` 等）のときだけ標準入力を読む。
pub fn run_cli(args: &[String]) -> i32 {
    let output = run_cli_inner(args, None);
    print!("{}", output.stdout);
    eprint!("{}", output.stderr);
    output.code
}

/// `stdin_override` はテスト用。`None` なら必要時に実際の標準入力を読む。
fn run_cli_inner(args: &[String], stdin_override: Option<&str>) -> Output {
    // 使い方エラーでも --json ならJSONで返せるよう、先に走査しておく。
    let json_requested = args.iter().any(|arg| arg == "--json");
    let parsed = match parse_args(args) {
        Ok(parsed) => parsed,
        Err(error) => return error_output(&error, json_requested),
    };
    let stdin_text = if parsed.command.needs_stdin() {
        match stdin_override {
            Some(text) => text.to_string(),
            None => {
                let mut buf = String::new();
                match std::io::stdin().read_to_string(&mut buf) {
                    Ok(_) => buf,
                    Err(e) => {
                        return error_output(
                            &CliError::error(
                                "io_error",
                                format!("標準入力を読めません: {e}"),
                            ),
                            parsed.json,
                        );
                    }
                }
            }
        }
    } else {
        String::new()
    };
    match execute(&parsed, &stdin_text) {
        Ok(reply) => {
            let stdout = if parsed.json {
                let mut body = json!({
                    "ok": true,
                    "command": parsed.command.name(),
                });
                if let Value::Object(map) = &mut body {
                    for (key, value) in reply.fields {
                        map.insert(key.to_string(), value);
                    }
                }
                format!("{body}\n")
            } else if reply.human.is_empty() {
                String::new()
            } else {
                format!("{}\n", reply.human)
            };
            Output { code: EXIT_OK, stdout, stderr: String::new() }
        }
        Err(error) => error_output(&error, parsed.json),
    }
}

fn error_output(error: &CliError, json: bool) -> Output {
    if json {
        let body = json!({
            "ok": false,
            "error": { "code": error.code, "message": error.message },
        });
        Output {
            code: error.exit,
            stdout: format!("{body}\n"),
            stderr: String::new(),
        }
    } else {
        Output {
            code: error.exit,
            stdout: String::new(),
            stderr: format!("エラー: {}\n", error.message),
        }
    }
}

// ---------------------------------------------------------------------------
// テスト（cargo test --lib cli:: で実行）
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn temp_data() -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "pita-cli-test-{}-{n}.dpapi",
            std::process::id()
        ))
    }

    fn cleanup(data: &PathBuf) {
        let _ = std::fs::remove_file(data);
        for suffix in [".cli-state.json", ".settings.json", ".sync.json"] {
            let mut path = data.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(path));
        }
    }

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// 一時データに対してコマンドを実行する（--data を自動で付ける）。
    fn run(data: &PathBuf, list: &[&str]) -> Output {
        run_stdin(data, list, "")
    }

    fn run_stdin(data: &PathBuf, list: &[&str], stdin: &str) -> Output {
        let mut full = vec!["--data".to_string(), data.display().to_string()];
        full.extend(args(list));
        run_cli_inner(&full, Some(stdin))
    }

    fn run_json(data: &PathBuf, list: &[&str]) -> (i32, Value) {
        let mut full = vec!["--json"];
        full.extend(list.iter().copied());
        let output = run(data, &full);
        let parsed: Value = serde_json::from_str(output.stdout.trim())
            .unwrap_or_else(|e| panic!("JSONでない出力: {} ({e})", output.stdout));
        (output.code, parsed)
    }

    fn add_id(data: &PathBuf, text: &str) -> String {
        let (code, json) = run_json(data, &["add", text]);
        assert_eq!(code, EXIT_OK, "{json}");
        json["id"].as_str().unwrap().to_string()
    }

    // ---- 引数解析 ----

    #[test]
    fn parse_list_and_global_flags_anywhere() {
        let parsed = parse_args(&args(&["list", "--json", "--limit", "5"])).unwrap();
        assert!(parsed.json);
        assert_eq!(parsed.command, Command::List { limit: 5 });
        let parsed = parse_args(&args(&["--data=/tmp/x.dpapi", "ls"])).unwrap();
        assert_eq!(parsed.data, Some(PathBuf::from("/tmp/x.dpapi")));
        assert_eq!(parsed.command, Command::List { limit: DISPLAY_LIMIT });
    }

    #[test]
    fn parse_history_prefix_and_search_words() {
        let parsed =
            parse_args(&args(&["history", "search", "会議", "メモ", "--limit=0"])).unwrap();
        assert_eq!(
            parsed.command,
            Command::Search { query: "会議 メモ".to_string(), limit: 0 }
        );
    }

    #[test]
    fn parse_add_with_separator_and_flags() {
        let parsed = parse_args(&args(&["add", "--", "-n", "hello"])).unwrap();
        assert_eq!(
            parsed.command,
            Command::Add {
                text: Some("-n hello".to_string()),
                stdin: false,
                force: false
            }
        );
        let parsed = parse_args(&args(&["add", "--stdin", "--force"])).unwrap();
        assert_eq!(
            parsed.command,
            Command::Add { text: None, stdin: true, force: true }
        );
    }

    #[test]
    fn parse_templates_and_queue() {
        let parsed = parse_args(&args(&[
            "templates", "add", "--group", "挨拶", "--note=朝", "おはようございます",
        ]))
        .unwrap();
        assert_eq!(
            parsed.command,
            Command::TemplatesAdd {
                group: Some("挨拶".to_string()),
                note: Some("朝".to_string()),
                text: Some("おはようございます".to_string()),
                stdin: false,
            }
        );
        let parsed = parse_args(&args(&["fifo", "start", "3", "1", "2"])).unwrap();
        assert_eq!(
            parsed.command,
            Command::Queue {
                mode: QueueMode::Fifo,
                action: QueueAction::Start {
                    ids: vec!["3".into(), "1".into(), "2".into()]
                },
            }
        );
        let parsed = parse_args(&args(&["lifo", "next"])).unwrap();
        assert_eq!(
            parsed.command,
            Command::Queue { mode: QueueMode::Lifo, action: QueueAction::Next }
        );
    }

    #[test]
    fn parse_usage_errors_are_exit_2() {
        for bad in [
            vec![],
            vec!["unknown"],
            vec!["get"],
            vec!["add"],
            vec!["add", "--bogus", "x"],
            vec!["list", "--limit", "abc"],
            vec!["templates"],
            vec!["templates", "bogus"],
            vec!["fifo"],
            vec!["fifo", "bogus"],
            vec!["pause", "extra"],
            vec!["autostart", "bogus"],
            vec!["autostart", "enable", "extra"],
            vec!["update", "bogus"],
            vec!["update", "check", "extra"],
        ] {
            let data = temp_data();
            let output = run(&data, &bad);
            assert_eq!(output.code, EXIT_USAGE, "args={bad:?} out={output:?}");
            cleanup(&data);
        }
    }

    #[test]
    fn cli_invocation_detection() {
        assert!(is_cli_invocation(&args(&["list"])));
        assert!(is_cli_invocation(&args(&["--json", "status"])));
        assert!(is_cli_invocation(&args(&["--data", "/tmp/x", "fifo", "next"])));
        assert!(is_cli_invocation(&args(&["--help"])));
        assert!(is_cli_invocation(&args(&["--version"])));
        assert!(is_cli_invocation(&args(&["autostart", "disable"])));
        assert!(is_cli_invocation(&args(&["update", "check"])));
        assert!(!is_cli_invocation(&args(&[])));
        assert!(!is_cli_invocation(&args(&["--json"])));
        assert!(!is_cli_invocation(&args(&["--autostart"])));
        assert!(!is_cli_invocation(&args(&["--after-update"])));
        assert!(!is_cli_invocation(&args(&["somefile.txt"])));
    }

    #[test]
    fn parse_autostart() {
        for (args_in, action) in [
            (vec!["autostart"], AutostartAction::Status),
            (vec!["autostart", "status"], AutostartAction::Status),
            (vec!["autostart", "enable"], AutostartAction::Enable),
            (vec!["autostart", "disable"], AutostartAction::Disable),
        ] {
            let parsed = parse_args(&args(&args_in)).unwrap();
            assert_eq!(parsed.command, Command::Autostart { action });
        }
    }

    #[test]
    fn parse_update() {
        for (args_in, action) in [
            (vec!["update"], UpdateAction::Status),
            (vec!["update", "status"], UpdateAction::Status),
            (vec!["update", "check"], UpdateAction::Check),
            (vec!["update", "download"], UpdateAction::Download),
            (vec!["update", "rollback"], UpdateAction::Rollback),
        ] {
            let parsed = parse_args(&args(&args_in)).unwrap();
            assert_eq!(parsed.command, Command::Update { action });
        }
    }

    #[test]
    fn autostart_status_does_not_touch_history() {
        // アンインストール前の解除に使うため、履歴ファイルが無くても動く。
        let data = temp_data();
        let (code, json) = run_json(&data, &["autostart", "status"]);
        assert_eq!(code, EXIT_OK);
        assert_eq!(json["command"], json!("autostart status"));
        assert!(json["autostart_enabled"].is_boolean());
        assert!(!data.exists());
        cleanup(&data);
    }

    // ---- 履歴 ----

    #[test]
    fn history_add_list_get_search_delete_clear() {
        let data = temp_data();
        let first_id = add_id(&data, "会議メモ: 明日10時");
        add_id(&data, "買い物リスト: 牛乳と卵");
        let (code, json) = run_json(&data, &["list"]);
        assert_eq!(code, EXIT_OK);
        assert_eq!(json["ok"], json!(true));
        assert_eq!(json["total"], json!(2));
        // 新しい順
        assert_eq!(json["items"][0]["text"], json!("買い物リスト: 牛乳と卵"));

        let output = run(&data, &["get", &first_id]);
        assert_eq!(output.stdout, "会議メモ: 明日10時\n");

        let (_, json) = run_json(&data, &["search", "会議"]);
        assert_eq!(json["total"], json!(1));
        let (_, json) = run_json(&data, &["search", "会議", "牛乳"]);
        assert_eq!(json["total"], json!(0));

        assert_eq!(run(&data, &["delete", &first_id]).code, EXIT_OK);
        let (code, json) = run_json(&data, &["get", &first_id]);
        assert_eq!(code, EXIT_ERROR);
        assert_eq!(json["ok"], json!(false));
        assert_eq!(json["error"]["code"], json!("not_found"));

        // 定型文は clear で残り、--all で消える
        assert_eq!(
            run(&data, &["templates", "add", "お世話になっております"]).code,
            EXIT_OK
        );
        let (_, json) = run_json(&data, &["clear"]);
        assert_eq!(json["cleared"], json!(1));
        assert_eq!(json["kept_templates"], json!(1));
        let (_, json) = run_json(&data, &["clear", "--all"]);
        assert_eq!(json["kept_templates"], json!(0));
        cleanup(&data);
    }

    #[test]
    fn history_add_deduplicates_to_front() {
        let data = temp_data();
        add_id(&data, "同じテキスト");
        add_id(&data, "別のテキスト");
        let (_, json) = run_json(&data, &["add", "同じテキスト"]);
        assert_eq!(json["deduplicated"], json!(true));
        let (_, json) = run_json(&data, &["list"]);
        assert_eq!(json["total"], json!(2));
        assert_eq!(json["items"][0]["text"], json!("同じテキスト"));
        assert_eq!(json["items"][0]["use_count"], json!(2));
        cleanup(&data);
    }

    #[test]
    fn add_from_stdin() {
        let data = temp_data();
        let output = run_stdin(&data, &["add", "--stdin"], "複数行の\nテキスト\n");
        assert_eq!(output.code, EXIT_OK);
        let (_, json) = run_json(&data, &["list"]);
        assert_eq!(json["items"][0]["text"], json!("複数行の\nテキスト"));
        cleanup(&data);
    }

    // ---- secret除外 ----

    #[test]
    fn secret_like_text_is_not_recorded() {
        let data = temp_data();
        let cases: [(&str, &str); 6] = [
            ("ghp_1234567890abcdefghijklmnopqrstuv", "known-token"),
            ("sk-ant-1234567890abcdefghijklmnop", "known-token"),
            ("password: hunter2example", "credential-assignment"),
            ("123456", "one-time-code"),
            ("Xk9#mQ2$vL8p", "password-like"),
            (
                "-----BEGIN RSA PRIVATE KEY-----\nMIIB\n-----END RSA PRIVATE KEY-----",
                "private-key",
            ),
        ];
        for (text, reason) in cases {
            let (code, json) = run_json(&data, &["add", text]);
            assert_eq!(code, EXIT_OK, "text={text}");
            assert_eq!(json["added"], json!(false), "text={text}");
            assert_eq!(json["excluded"], json!(true), "text={text}");
            assert_eq!(json["reason"], json!(reason), "text={text}");
        }
        // --force でも除外は迂回できない
        let (_, json) = run_json(&data, &["add", "--force", "123456"]);
        assert_eq!(json["excluded"], json!(true));
        // 何も記録されていない
        let (_, json) = run_json(&data, &["list"]);
        assert_eq!(json["total"], json!(0));
        cleanup(&data);
    }

    #[test]
    fn ordinary_text_is_not_excluded() {
        for text in [
            "会議メモ: 明日の定例は10時から",
            "https://example.com/pita/native-prototype",
            "user@example.com",
            "cargo check --target x86_64-pc-windows-msvc",
            "お世話になっております。ご確認よろしくお願いいたします。",
            "090-0000-0000",
        ] {
            let decision = check_excluded(text, &[], crate::core::exclude::PatternMode::Plain);
            assert!(!decision.excluded, "text={text}");
        }
    }

    // ---- 一時停止 ----

    #[test]
    fn pause_blocks_add_unless_forced() {
        let data = temp_data();
        run(&data, &["pause"]);
        let (code, json) = run_json(&data, &["add", "止まっている間のコピー"]);
        assert_eq!(code, EXIT_OK);
        assert_eq!(json["added"], json!(false));
        assert_eq!(json["paused"], json!(true));
        let (_, json) = run_json(&data, &["add", "--force", "明示的に入れる"]);
        assert_eq!(json["added"], json!(true));
        run(&data, &["resume"]);
        let (_, json) = run_json(&data, &["add", "再開後のコピー"]);
        assert_eq!(json["added"], json!(true));
        let (_, json) = run_json(&data, &["status"]);
        assert_eq!(json["paused"], json!(false));
        assert_eq!(json["history_count"], json!(2));
        cleanup(&data);
    }

    // ---- 定型文 ----

    #[test]
    fn templates_add_list_get_delete() {
        let data = temp_data();
        run(&data, &["templates", "add", "--group", "挨拶", "--note", "朝", "おはようございます"]);
        run(&data, &["templates", "add", "--group", "連絡", "承知いたしました"]);
        // 同じ本文は更新になる
        let (_, json) = run_json(
            &data,
            &["templates", "add", "--group", "挨拶", "--note", "朝・更新", "おはようございます"],
        );
        assert_eq!(json["updated"], json!(true));
        let (_, json) = run_json(&data, &["templates", "list"]);
        assert_eq!(json["total"], json!(2));
        let (_, json) = run_json(&data, &["templates", "list", "--group", "挨拶"]);
        assert_eq!(json["total"], json!(1));
        assert_eq!(json["items"][0]["note"], json!("朝・更新"));
        let id = json["items"][0]["id"].as_str().unwrap().to_string();
        let output = run(&data, &["templates", "get", &id]);
        assert_eq!(output.stdout, "おはようございます\n");
        assert_eq!(run(&data, &["templates", "delete", &id]).code, EXIT_OK);
        assert_eq!(run(&data, &["templates", "get", &id]).code, EXIT_ERROR);
        cleanup(&data);
    }

    #[test]
    fn templates_csv_roundtrip() {
        let data = temp_data();
        let csv = "グループ,メモ,本文\r\n挨拶,朝,\"おはようございます、\r\n本日もよろしくお願いいたします\"\r\n連絡,,承知いたしました\r\n,,\"引用符\"\"入り\"\r\n";
        let output = run_stdin(&data, &["templates", "import", "-"], csv);
        assert_eq!(output.code, EXIT_OK, "{output:?}");
        let (_, json) = run_json(&data, &["templates", "export"]);
        assert_eq!(json["exported"], json!(3));
        let exported = json["csv"].as_str().unwrap().to_string();

        let data2 = temp_data();
        let output = run_stdin(&data2, &["templates", "import", "-"], &exported);
        assert_eq!(output.code, EXIT_OK, "{output:?}");
        let (_, json) = run_json(&data2, &["templates", "list", "--limit", "0"]);
        assert_eq!(json["total"], json!(3));
        let texts: Vec<&str> = json["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["text"].as_str().unwrap())
            .collect();
        assert!(texts.contains(&"おはようございます、\r\n本日もよろしくお願いいたします"));
        assert!(texts.contains(&"引用符\"入り"));
        // 再取り込みは更新として数える
        let output = run_stdin(&data2, &["--json", "templates", "import", "-"], &exported);
        let json: Value = serde_json::from_str(output.stdout.trim()).unwrap();
        assert_eq!(json["added"], json!(0));
        assert_eq!(json["updated"], json!(3));
        cleanup(&data);
        cleanup(&data2);
    }

    // ---- FIFO / LIFO ----

    #[test]
    fn fifo_start_with_ids_next_undo_stop() {
        let data = temp_data();
        let id1 = add_id(&data, "1件目");
        let id2 = add_id(&data, "2件目");
        let id3 = add_id(&data, "3件目");
        // 指定順に貼る
        let (code, _) = run_json(&data, &["fifo", "start", &id1, &id2, &id3]);
        assert_eq!(code, EXIT_OK);
        assert_eq!(run(&data, &["fifo", "next"]).stdout, "1件目\n");
        assert_eq!(run(&data, &["fifo", "next"]).stdout, "2件目\n");
        let (_, json) = run_json(&data, &["fifo", "status"]);
        assert_eq!(json["queue"]["remaining"], json!(1));
        assert_eq!(json["queue"]["next"]["text"], json!("3件目"));
        run(&data, &["fifo", "undo"]);
        assert_eq!(run(&data, &["fifo", "next"]).stdout, "2件目\n");
        assert_eq!(run(&data, &["fifo", "next"]).stdout, "3件目\n");
        // 完了後の next はエラー
        let output = run(&data, &["fifo", "next"]);
        assert_eq!(output.code, EXIT_ERROR);
        let (_, json) = run_json(&data, &["fifo", "stop"]);
        assert_eq!(json["discarded"], json!(0));
        // 止めた後の next は no_queue
        let (code, json) = run_json(&data, &["fifo", "next"]);
        assert_eq!(code, EXIT_ERROR);
        assert_eq!(json["error"]["code"], json!("no_queue"));
        cleanup(&data);
    }

    #[test]
    fn lifo_start_reverses_order() {
        let data = temp_data();
        let id1 = add_id(&data, "最初にコピー");
        let id2 = add_id(&data, "次にコピー");
        run(&data, &["lifo", "start", &id1, &id2]);
        assert_eq!(run(&data, &["lifo", "next"]).stdout, "次にコピー\n");
        assert_eq!(run(&data, &["lifo", "next"]).stdout, "最初にコピー\n");
        run(&data, &["lifo", "stop"]);
        cleanup(&data);
    }

    #[test]
    fn queue_collect_mode_add_goes_to_queue_only() {
        let data = temp_data();
        run(&data, &["fifo", "start"]);
        let (_, json) = run_json(&data, &["add", "集める1"]);
        assert_eq!(json["queued"], json!(true));
        run(&data, &["add", "集める2"]);
        // secret除外はキュー収集中でも効く
        let (_, json) = run_json(&data, &["add", "123456"]);
        assert_eq!(json["excluded"], json!(true));
        // 履歴には残っていない
        let (_, json) = run_json(&data, &["list"]);
        assert_eq!(json["total"], json!(0));
        assert_eq!(run(&data, &["fifo", "next"]).stdout, "集める1\n");
        assert_eq!(run(&data, &["fifo", "next"]).stdout, "集める2\n");
        run(&data, &["fifo", "stop"]);
        cleanup(&data);
    }

    #[test]
    fn lifo_collect_mode_newest_first() {
        let data = temp_data();
        run(&data, &["lifo", "start"]);
        run(&data, &["add", "先に集めた"]);
        run(&data, &["add", "後に集めた"]);
        assert_eq!(run(&data, &["lifo", "next"]).stdout, "後に集めた\n");
        assert_eq!(run(&data, &["lifo", "next"]).stdout, "先に集めた\n");
        run(&data, &["lifo", "stop"]);
        cleanup(&data);
    }

    #[test]
    fn queue_wrong_mode_and_replace() {
        let data = temp_data();
        run(&data, &["fifo", "start"]);
        let (code, json) = run_json(&data, &["lifo", "next"]);
        assert_eq!(code, EXIT_ERROR);
        assert_eq!(json["error"]["code"], json!("wrong_mode"));
        // status は実態を返す
        let (_, json) = run_json(&data, &["lifo", "status"]);
        assert_eq!(json["queue"]["mode"], json!("fifo"));
        // 別モードで start すると置き換わり、その旨が返る
        let (_, json) = run_json(&data, &["lifo", "start"]);
        assert_eq!(json["replaced"], json!("fifo"));
        run(&data, &["lifo", "stop"]);
        cleanup(&data);
    }

    #[test]
    fn fifo_start_unknown_id_fails_without_starting() {
        let data = temp_data();
        let id = add_id(&data, "ある項目");
        let output = run(&data, &["fifo", "start", &id, "no-such-id"]);
        assert_eq!(output.code, EXIT_ERROR);
        let (_, json) = run_json(&data, &["fifo", "status"]);
        assert_eq!(json["queue"], Value::Null);
        cleanup(&data);
    }

    // ---- 出力形式・永続化 ----

    #[test]
    fn version_status_help() {
        let data = temp_data();
        let (code, json) = run_json(&data, &["version"]);
        assert_eq!(code, EXIT_OK);
        assert_eq!(json["name"], json!("pita"));
        assert!(json["version"].as_str().is_some());
        let output = run(&data, &["help"]);
        assert_eq!(output.code, EXIT_OK);
        assert!(output.stdout.contains("templates import"));
        let (_, json) = run_json(&data, &["status"]);
        assert_eq!(json["history_count"], json!(0));
        assert_eq!(json["queue"], Value::Null);
        cleanup(&data);
    }

    #[test]
    fn json_error_shape_and_human_error_goes_to_stderr() {
        let data = temp_data();
        let output = run(&data, &["--json", "get", "no-such-id"]);
        assert_eq!(output.code, EXIT_ERROR);
        assert!(output.stderr.is_empty());
        let json: Value = serde_json::from_str(output.stdout.trim()).unwrap();
        assert_eq!(json["ok"], json!(false));
        let output = run(&data, &["get", "no-such-id"]);
        assert_eq!(output.code, EXIT_ERROR);
        assert!(output.stdout.is_empty());
        assert!(output.stderr.contains("no-such-id"));
        cleanup(&data);
    }

    #[test]
    fn store_persists_and_corrupt_store_is_not_overwritten() {
        let data = temp_data();
        add_id(&data, "永続化テスト");
        // 別プロセス相当（毎回ファイルから読む）でも見える
        let (_, json) = run_json(&data, &["list"]);
        assert_eq!(json["total"], json!(1));
        std::fs::write(&data, "{壊れたJSON").unwrap();
        let output = run(&data, &["add", "上書きされてはいけない"]);
        assert_eq!(output.code, EXIT_ERROR);
        assert_eq!(std::fs::read_to_string(&data).unwrap(), "{壊れたJSON");
        cleanup(&data);
    }
}
