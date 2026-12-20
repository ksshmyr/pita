//! バックアップの書き出し／読み込み (Tauri 版 `src/lib/backup.ts` を移植)。
//!
//! 方針は現行と同一:
//! - 保存時暗号化は Windows DPAPI (storage.rs)。バックアップファイルは
//!   別 PC へ持ち出せる必要があるため DPAPI では読めない。パスフレーズを
//!   入れた場合だけ AES-256-GCM (PBKDF2-HMAC-SHA256、210,000 回、
//!   salt 16 バイト、IV 12 バイト) で暗号化し、空なら平文 JSON。
//!   形式・パラメータ・base64 表現は現行と完全互換で、Tauri 版で書き出した
//!   暗号化バックアップをこちらで読め、逆も読める (WebCrypto の
//!   AES-GCM は認証タグを暗号文末尾に付ける形式で、RustCrypto `aes-gcm`
//!   も同じ。相互運用はテストの固定フィクスチャで検証する)。
//! - 読み込みは上書きせず [`merge_histories`] で統合する。
//!
//! 暗号ライブラリについて: AES-GCM / PBKDF2 を自前実装するのは論外で、
//! Windows BCrypt (CNG) でも可能だが、(1) Linux でテストできず相互運用の
//! 検証が実機頼みになる、(2) unsafe なハンドル管理が増える、ため
//! RustCrypto の `aes-gcm` + `pbkdf2` (+ `sha2`) を使う。乱数は
//! `getrandom` (Windows では BCryptGenRandom)。base64 は `base64` クレート。

use std::collections::{HashMap, HashSet};

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;

use crate::core::history::{trim_to_limit, HistoryItem};
use crate::storage::parse_items_value;

pub const BACKUP_VERSION: i64 = 1;
const PBKDF2_ITERATIONS: u32 = 210_000;
/// 壊れた・細工されたファイルで鍵導出が暴走しないための上限 (現行と同一)。
const MAX_PBKDF2_ITERATIONS: u32 = 2_000_000;


#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlainBackup {
    pub app: String,
    pub kind: String,
    pub version: i64,
    pub exported_at: i64,
    pub items: Vec<HistoryItem>,
}

pub fn create_backup(items: Vec<HistoryItem>, now_ms: i64) -> PlainBackup {
    PlainBackup {
        app: "pita".into(),
        kind: "backup".into(),
        version: BACKUP_VERSION,
        exported_at: now_ms,
        items,
    }
}

/// 平文バックアップの JSON 文字列 (現行 UI の `JSON.stringify(..., null, 2)`)。
pub fn export_backup_json(items: Vec<HistoryItem>, now_ms: i64) -> String {
    serde_json::to_string_pretty(&create_backup(items, now_ms))
        .expect("PlainBackup serialization cannot fail")
}

/// バックアップとして妥当な項目か (現行 `isHistoryItem`:
/// id / text が文字列、copiedAt / useCount が数値)。
fn is_history_item(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    matches!(obj.get("id"), Some(Value::String(_)))
        && matches!(obj.get("text"), Some(Value::String(_)))
        && matches!(obj.get("copiedAt"), Some(v) if v.is_number())
        && matches!(obj.get("useCount"), Some(v) if v.is_number())
}

/// 平文バックアップとして読む。形式が違えば例外。壊れた項目は捨てる
/// (現行 `parseBackup`)。
pub fn parse_backup(text: &str) -> Result<PlainBackup, String> {
    let parsed: Value = serde_json::from_str(text)
        .map_err(|_| "pitaのバックアップファイルではありません".to_string())?;
    let valid = parsed.get("app").and_then(Value::as_str) == Some("pita")
        && parsed.get("kind").and_then(Value::as_str) == Some("backup")
        && matches!(parsed.get("items"), Some(Value::Array(_)));
    if !valid {
        return Err("pitaのバックアップファイルではありません".to_string());
    }
    let raw_items: Vec<Value> = parsed["items"]
        .as_array()
        .expect("checked above")
        .iter()
        .filter(|item| is_history_item(item))
        .cloned()
        .collect();
    let items = parse_items_value(&Value::Array(raw_items))?;
    Ok(PlainBackup {
        app: "pita".into(),
        kind: "backup".into(),
        version: parsed
            .get("version")
            .and_then(Value::as_i64)
            .unwrap_or(BACKUP_VERSION),
        exported_at: parsed.get("exportedAt").and_then(Value::as_i64).unwrap_or(0),
        items,
    })
}

pub fn is_encrypted_backup_text(text: &str) -> bool {
    let Ok(parsed) = serde_json::from_str::<Value>(text) else {
        return false;
    };
    parsed.get("app").and_then(Value::as_str) == Some("pita")
        && parsed.get("kind").and_then(Value::as_str) == Some("encrypted-backup")
}

fn b64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn b64_decode(text: &str) -> Result<Vec<u8>, String> {
    base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|e| e.to_string())
}

fn derive_key(passphrase: &str, salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(passphrase.as_bytes(), salt, iterations, &mut key);
    key
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct EncryptedBackup {
    app: &'static str,
    kind: &'static str,
    version: i64,
    exported_at: i64,
    kdf: KdfParams,
    cipher: CipherParams,
    data: String,
}

#[derive(Serialize)]
struct KdfParams {
    name: &'static str,
    hash: &'static str,
    iterations: u32,
    salt: String,
}

#[derive(Serialize)]
struct CipherParams {
    name: &'static str,
    iv: String,
}

/// パスフレーズで暗号化したバックアップ文字列を作る (現行 `encryptBackup`)。
pub fn encrypt_backup(
    items: Vec<HistoryItem>,
    passphrase: &str,
    now_ms: i64,
) -> Result<String, String> {
    if passphrase.is_empty() {
        return Err("パスフレーズが空です".to_string());
    }
    let mut salt = [0u8; 16];
    let mut iv = [0u8; 12];
    getrandom::fill(&mut salt).map_err(|e| e.to_string())?;
    getrandom::fill(&mut iv).map_err(|e| e.to_string())?;
    let key = derive_key(passphrase, &salt, PBKDF2_ITERATIONS);
    let cipher = Aes256Gcm::new_from_slice(&key).expect("32-byte key");
    let plaintext = serde_json::to_vec(&create_backup(items, now_ms))
        .expect("PlainBackup serialization cannot fail");
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&iv), plaintext.as_ref())
        .map_err(|_| "暗号化に失敗しました".to_string())?;
    let encrypted = EncryptedBackup {
        app: "pita",
        kind: "encrypted-backup",
        version: BACKUP_VERSION,
        exported_at: now_ms,
        kdf: KdfParams {
            name: "PBKDF2",
            hash: "SHA-256",
            iterations: PBKDF2_ITERATIONS,
            salt: b64_encode(&salt),
        },
        cipher: CipherParams {
            name: "AES-GCM",
            iv: b64_encode(&iv),
        },
        data: b64_encode(&ciphertext),
    };
    Ok(serde_json::to_string_pretty(&encrypted)
        .expect("EncryptedBackup serialization cannot fail"))
}

/// 暗号化バックアップを復号する。パスフレーズ違いは例外
/// (現行 `decryptBackup`)。
///
/// 現行との差分: IV が 12 バイトでない暗号文は WebCrypto では復号できる
/// 場合があるが、`aes-gcm` は 96 ビット nonce 前提のため弾く
/// (pita が書き出す形式は常に 12 バイト)。
pub fn decrypt_backup(text: &str, passphrase: &str) -> Result<PlainBackup, String> {
    if passphrase.is_empty() {
        return Err("パスフレーズを入力してください".to_string());
    }
    let parsed: Value = serde_json::from_str(text)
        .map_err(|_| "暗号化バックアップではありません".to_string())?;
    if parsed.get("app").and_then(Value::as_str) != Some("pita")
        || parsed.get("kind").and_then(Value::as_str) != Some("encrypted-backup")
    {
        return Err("暗号化バックアップではありません".to_string());
    }
    // 壊れた・細工されたファイルで鍵導出が暴走しないよう、形式を先に検証する
    let broken = || "暗号化バックアップの形式が壊れています".to_string();
    let kdf = parsed.get("kdf").ok_or_else(broken)?;
    let cipher_params = parsed.get("cipher").ok_or_else(broken)?;
    let salt_b64 = kdf.get("salt").and_then(Value::as_str).ok_or_else(broken)?;
    let iterations = kdf
        .get("iterations")
        .and_then(Value::as_u64)
        .filter(|&n| (1..=MAX_PBKDF2_ITERATIONS as u64).contains(&n))
        .ok_or_else(broken)? as u32;
    let iv_b64 = cipher_params
        .get("iv")
        .and_then(Value::as_str)
        .ok_or_else(broken)?;
    let data_b64 = parsed
        .get("data")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(broken)?;
    let salt = b64_decode(salt_b64).map_err(|_| broken())?;
    let iv = b64_decode(iv_b64).map_err(|_| broken())?;
    let ciphertext = b64_decode(data_b64).map_err(|_| broken())?;
    if iv.len() != 12 {
        return Err(broken());
    }

    let key = derive_key(passphrase, &salt, iterations);
    let cipher = Aes256Gcm::new_from_slice(&key).expect("32-byte key");
    let plaintext = cipher
        .decrypt(Nonce::from_slice(&iv), ciphertext.as_ref())
        .map_err(|_| "パスフレーズが違うか、ファイルが壊れています".to_string())?;
    let text = String::from_utf8(plaintext)
        .map_err(|_| "パスフレーズが違うか、ファイルが壊れています".to_string())?;
    parse_backup(&text)
}

fn dedupe_key(item: &HistoryItem) -> String {
    if !item.is_image() {
        return format!("text:{}", item.text);
    }
    // dataUrl のない壊れた画像同士を同一視しない
    match &item.image_data_url {
        Some(url) => format!("image:{url}"),
        None => format!("image-id:{}", item.id),
    }
}

/// 読み込んだ履歴を今の履歴へ統合する (上書きしない、現行 `mergeHistories`)。
/// 同じ内容は 1 件にまとめ、使用回数は大きい方、ピン留めはどちらかにあれば
/// 残し、グループ・メモは新しい方を優先する (なければ古い方)。
/// 新しい順に並べ直し上限も守る。内容が違うのに ID が重なる項目は、
/// ID を振り直して両方残す。
pub fn merge_histories(
    current: Vec<HistoryItem>,
    incoming: Vec<HistoryItem>,
) -> Vec<HistoryItem> {
    // 挿入順を保つため、キー列とマップを併用する (現行の Map と同じ順序)
    let mut order: Vec<String> = Vec::new();
    let mut by_key: HashMap<String, HistoryItem> = HashMap::new();
    for item in current.into_iter().chain(incoming) {
        let key = dedupe_key(&item);
        match by_key.get(&key) {
            None => {
                order.push(key.clone());
                by_key.insert(key, item);
            }
            Some(existing) => {
                let (newer, older) = if item.copied_at >= existing.copied_at {
                    (item.clone(), existing.clone())
                } else {
                    (existing.clone(), item.clone())
                };
                let merged = HistoryItem {
                    use_count: existing.use_count.max(item.use_count),
                    pinned: existing.pinned || item.pinned,
                    group: newer.group.clone().or_else(|| older.group.clone()),
                    note: newer.note.clone().or_else(|| older.note.clone()),
                    ..newer
                };
                by_key.insert(key, merged);
            }
        }
    }
    let mut merged: Vec<HistoryItem> = order
        .iter()
        .map(|key| by_key.remove(key).expect("key from order"))
        .collect();
    // 新しい順。同時刻は現在の履歴が先 (安定ソートで挿入順を保つ)
    merged.sort_by(|a, b| b.copied_at.cmp(&a.copied_at));

    let mut used_ids: HashSet<String> = merged.iter().map(|item| item.id.clone()).collect();
    let mut seen_ids: HashSet<String> = HashSet::new();
    for item in &mut merged {
        if seen_ids.insert(item.id.clone()) {
            continue;
        }
        let mut suffix = 2usize;
        while used_ids.contains(&format!("{}-{suffix}", item.id)) {
            suffix += 1;
        }
        item.id = format!("{}-{suffix}", item.id);
        used_ids.insert(item.id.clone());
        seen_ids.insert(item.id.clone());
    }
    trim_to_limit(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, text: &str, copied_at: i64) -> HistoryItem {
        HistoryItem::new_text(id, text, copied_at)
    }

    fn image_item(id: &str, copied_at: i64) -> HistoryItem {
        HistoryItem {
            kind: crate::core::history::ItemKind::Image,
            image_data_url: Some(format!("data:image/png;base64,{id}")),
            image_width: Some(100),
            image_height: Some(50),
            ..item(id, "", copied_at)
        }
    }

    #[test]
    fn plain_backup_round_trip_all_fields() {
        let mut pinned = item("a", "挨拶", 100);
        pinned.pinned = true;
        pinned.group = Some("連絡".into());
        pinned.note = Some("朝礼".into());
        pinned.use_count = 7;
        let items = vec![pinned, image_item("img", 90), item("b", "通常", 80)];
        let parsed = parse_backup(&export_backup_json(items.clone(), 12345)).unwrap();
        assert_eq!(parsed.app, "pita");
        assert_eq!(parsed.kind, "backup");
        assert_eq!(parsed.version, 1);
        assert_eq!(parsed.exported_at, 12345);
        assert_eq!(parsed.items, items);
    }

    #[test]
    fn plain_backup_empty_round_trip() {
        let parsed = parse_backup(&export_backup_json(Vec::new(), 1)).unwrap();
        assert!(parsed.items.is_empty());
    }

    #[test]
    fn parse_backup_rejects_wrong_format() {
        for text in [
            "not json",
            "",
            "null",
            "123",
            "\"文字列\"",
            "[]",
            r#"{"app":"pita","kind":"encrypted-backup","items":[]}"#,
            r#"{"app":"PITA","kind":"backup","items":[]}"#,
            r#"{"app":"pita","kind":"backup","items":{}}"#,
            r#"{"app":"pita","kind":"backup"}"#,
            r#"{"app":"other"}"#,
        ] {
            assert_eq!(
                parse_backup(text).unwrap_err(),
                "pitaのバックアップファイルではありません",
                "{text}"
            );
        }
    }

    #[test]
    fn parse_backup_defaults_missing_version_and_exported_at() {
        let parsed = parse_backup(
            r#"{"app":"pita","kind":"backup","version":"x","items":[]}"#,
        )
        .unwrap();
        assert_eq!(parsed.version, 1);
        assert_eq!(parsed.exported_at, 0);
    }

    #[test]
    fn parse_backup_drops_only_broken_items() {
        let text = serde_json::json!({
            "app": "pita", "kind": "backup", "version": 1, "exportedAt": 0,
            "items": [
                {"id": "ok", "text": "正常", "copiedAt": 1, "useCount": 1},
                {"id": 1, "text": "x", "copiedAt": 1, "useCount": 1},
                {"id": "a", "copiedAt": 1, "useCount": 1},
                {"id": "b", "text": "x", "copiedAt": "1", "useCount": 1},
                {"id": "c", "text": "x", "copiedAt": 1, "useCount": "1"},
                null,
                "文字列",
                [1, 2],
            ],
        })
        .to_string();
        let parsed = parse_backup(&text).unwrap();
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].id, "ok");
    }

    #[test]
    fn is_encrypted_backup_text_detection() {
        assert!(!is_encrypted_backup_text(&export_backup_json(Vec::new(), 1)));
        assert!(!is_encrypted_backup_text("not json"));
        assert!(!is_encrypted_backup_text("null"));
        assert!(!is_encrypted_backup_text("[]"));
        assert!(is_encrypted_backup_text(
            r#"{"app":"pita","kind":"encrypted-backup"}"#
        ));
    }

    #[test]
    fn encrypted_backup_round_trip() {
        let text = encrypt_backup(vec![item("a", "秘密のメモ", 100)], "correct horse", 200)
            .unwrap();
        assert!(is_encrypted_backup_text(&text));
        assert!(!text.contains("秘密のメモ"));
        let restored = decrypt_backup(&text, "correct horse").unwrap();
        assert_eq!(restored.items[0].text, "秘密のメモ");
        assert_eq!(restored.exported_at, 200);
    }

    /// Tauri 版 (WebCrypto) が書き出した暗号化バックアップをそのまま読めること。
    /// フィクスチャは Node の WebCrypto で backup.ts と同じ手順・パラメータ
    /// (salt/IV 固定) で生成したもの。
    #[test]
    fn decrypts_webcrypto_backup_fixture() {
        let text = r#"{
          "app": "pita",
          "kind": "encrypted-backup",
          "version": 1,
          "exportedAt": 200,
          "kdf": {
            "name": "PBKDF2",
            "hash": "SHA-256",
            "iterations": 210000,
            "salt": "MDEyMzQ1Njc4OWFiY2RlZg=="
          },
          "cipher": {
            "name": "AES-GCM",
            "iv": "MDEyMzQ1Njc4OWFi"
          },
          "data": "0x4KydABL5x2Q7eKjzRq3mKXQjvab2ZQl/xAORMHgSdC4ERvBwM/bEuZvVTBJm4XCg57OODqwUayplDU1cK0jbx17ftlL//qFEDDJz+JagF3aUJF+6vjMuKVbBSOby/XMd5vaxQOQntC5Kk1vwOsIUvT7+cYIXavhOnuuPaldETBRpLlAEAdw0I49lEp/P3yko0T7VQ="
        }"#;
        let restored = decrypt_backup(text, "correct horse").unwrap();
        assert_eq!(restored.items.len(), 1);
        assert_eq!(restored.items[0].text, "秘密のメモ");
        assert_eq!(restored.exported_at, 200);
    }

    #[test]
    fn encrypted_backup_japanese_passphrase() {
        let text = encrypt_backup(vec![item("a", "秘密", 100)], "合言葉🔑パス", 200).unwrap();
        let restored = decrypt_backup(&text, "合言葉🔑パス").unwrap();
        assert_eq!(restored.items[0].text, "秘密");
        assert_eq!(restored.exported_at, 200);
    }

    #[test]
    fn encrypted_backup_ciphertext_differs_each_time() {
        let a = encrypt_backup(vec![item("a", "x", 1)], "pass", 0).unwrap();
        let b = encrypt_backup(vec![item("a", "x", 1)], "pass", 0).unwrap();
        assert_ne!(a, b);
        assert_eq!(decrypt_backup(&a, "pass").unwrap().items.len(), 1);
        assert_eq!(decrypt_backup(&b, "pass").unwrap().items.len(), 1);
    }

    #[test]
    fn empty_passphrase_rejected_but_whitespace_ok() {
        assert!(encrypt_backup(Vec::new(), "", 0).is_err());
        let text = encrypt_backup(vec![item("a", "x", 1)], "   ", 0).unwrap();
        assert_eq!(decrypt_backup(&text, "   ").unwrap().items.len(), 1);
        assert!(decrypt_backup(&text, "").is_err());
    }

    #[test]
    fn wrong_passphrase_is_error() {
        let text = encrypt_backup(vec![item("a", "x", 1)], "right", 0).unwrap();
        assert_eq!(
            decrypt_backup(&text, "wrong").unwrap_err(),
            "パスフレーズが違うか、ファイルが壊れています"
        );
    }

    #[test]
    fn tampered_data_salt_iv_are_errors() {
        let text = encrypt_backup(vec![item("a", "x", 1)], "pass", 0).unwrap();
        let flip = |s: &str| {
            let mut chars = s.chars();
            let first = chars.next().unwrap();
            format!("{}{}", if first == 'A' { 'B' } else { 'A' }, chars.as_str())
        };
        for path in ["/data", "/kdf/salt", "/cipher/iv"] {
            let mut obj: Value = serde_json::from_str(&text).unwrap();
            let target = obj.pointer_mut(path).unwrap();
            *target = Value::String(flip(target.as_str().unwrap()));
            assert!(
                decrypt_backup(&obj.to_string(), "pass").is_err(),
                "{path}"
            );
        }
    }

    #[test]
    fn decrypt_rejects_plain_and_broken_json() {
        assert_eq!(
            decrypt_backup(&export_backup_json(Vec::new(), 1), "pass").unwrap_err(),
            "暗号化バックアップではありません"
        );
        assert!(decrypt_backup("not json", "pass").is_err());
        assert_eq!(
            decrypt_backup("null", "pass").unwrap_err(),
            "暗号化バックアップではありません"
        );
    }

    #[test]
    fn decrypt_rejects_broken_kdf_cipher_shapes() {
        let base = serde_json::json!({
            "app": "pita", "kind": "encrypted-backup", "version": 1, "exportedAt": 0,
        });
        let cases = [
            base.clone(),
            serde_json::json!({"app":"pita","kind":"encrypted-backup","version":1,"exportedAt":0,
                "kdf":{"salt":"AAAA","iterations":1000},"data":"AAAA"}),
            serde_json::json!({"app":"pita","kind":"encrypted-backup","version":1,"exportedAt":0,
                "cipher":{"iv":"AAAA"},"data":"AAAA"}),
            serde_json::json!({"app":"pita","kind":"encrypted-backup","version":1,"exportedAt":0,
                "kdf":{"salt":123,"iterations":1000},"cipher":{"iv":"AAAA"},"data":"AAAA"}),
            serde_json::json!({"app":"pita","kind":"encrypted-backup","version":1,"exportedAt":0,
                "kdf":{"salt":"!!!not-base64!!!","iterations":1000},
                "cipher":{"iv":"AAAA"},"data":"AAAA"}),
        ];
        for obj in cases {
            assert_eq!(
                decrypt_backup(&obj.to_string(), "pass").unwrap_err(),
                "暗号化バックアップの形式が壊れています",
                "{obj}"
            );
        }
    }

    #[test]
    fn decrypt_rejects_absurd_iterations_before_deriving() {
        let text = encrypt_backup(vec![item("a", "x", 1)], "pass", 0).unwrap();
        for iterations in [
            serde_json::json!(0),
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!(999_999_999),
        ] {
            let mut obj: Value = serde_json::from_str(&text).unwrap();
            obj["kdf"]["iterations"] = iterations;
            assert_eq!(
                decrypt_backup(&obj.to_string(), "pass").unwrap_err(),
                "暗号化バックアップの形式が壊れています"
            );
        }
    }

    #[test]
    fn merge_dedupes_keeping_pin_note_and_max_use_count() {
        let mut current_item = item("a", "同じ", 100);
        current_item.use_count = 2;
        let mut incoming_item = item("b", "同じ", 200);
        incoming_item.pinned = true;
        incoming_item.note = Some("メモ".into());
        incoming_item.use_count = 5;
        let merged = merge_histories(
            vec![current_item],
            vec![incoming_item, item("c", "別", 150)],
        );
        assert_eq!(merged.len(), 2);
        let same = merged.iter().find(|i| i.text == "同じ").unwrap();
        assert!(same.pinned);
        assert_eq!(same.note.as_deref(), Some("メモ"));
        assert_eq!(same.use_count, 5);
        assert_eq!(merged[0].text, "同じ");
    }

    #[test]
    fn merge_empty_and_one_side() {
        assert!(merge_histories(Vec::new(), Vec::new()).is_empty());
        assert_eq!(
            merge_histories(vec![item("a", "x", 1)], Vec::new())[0].id,
            "a"
        );
        assert_eq!(
            merge_histories(Vec::new(), vec![item("b", "y", 1)])[0].id,
            "b"
        );
    }

    #[test]
    fn merge_prefers_newer_group_note_falling_back_to_older() {
        let mut current_item = item("a", "同じ", 100);
        current_item.pinned = true;
        current_item.group = Some("旧".into());
        current_item.note = Some("旧メモ".into());
        let mut incoming_item = item("b", "同じ", 200);
        incoming_item.pinned = true;
        incoming_item.group = Some("新".into());
        let merged = merge_histories(vec![current_item], vec![incoming_item]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].group.as_deref(), Some("新"));
        assert_eq!(merged[0].note.as_deref(), Some("旧メモ"));
        assert_eq!(merged[0].copied_at, 200);
    }

    #[test]
    fn merge_use_count_max_and_pin_from_either_side() {
        let mut current_item = item("a", "同じ", 200);
        current_item.use_count = 3;
        let mut incoming_item = item("b", "同じ", 100);
        incoming_item.use_count = 9;
        incoming_item.pinned = true;
        let merged = merge_histories(vec![current_item], vec![incoming_item]);
        assert_eq!(merged[0].use_count, 9);
        assert!(merged[0].pinned);
        assert_eq!(merged[0].copied_at, 200);

        let unpinned = merge_histories(vec![item("a", "x", 1)], vec![item("b", "x", 2)]);
        assert!(!unpinned[0].pinned);
    }

    #[test]
    fn merge_images_dedupe_by_data_url_broken_images_stay_separate() {
        let mut newer = image_item("b", 200);
        newer.image_data_url = Some("data:image/png;base64,a".into());
        let merged = merge_histories(vec![image_item("a", 100)], vec![newer]);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].copied_at, 200);

        let broken = |id: &str, at: i64| HistoryItem {
            kind: crate::core::history::ItemKind::Image,
            ..item(id, "", at)
        };
        assert_eq!(
            merge_histories(vec![broken("x", 100), broken("y", 200)], Vec::new()).len(),
            2
        );
    }

    #[test]
    fn merge_text_and_image_with_same_empty_text_are_distinct() {
        let merged = merge_histories(vec![item("t", "", 100)], vec![image_item("img", 200)]);
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn merge_same_id_different_content_renames_id_keeps_both() {
        let merged = merge_histories(
            vec![item("dup", "こちら", 100)],
            vec![item("dup", "あちら", 200)],
        );
        assert_eq!(merged.len(), 2);
        let unique: HashSet<&str> = merged.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(unique.len(), 2);
        let mut texts: Vec<&str> = merged.iter().map(|i| i.text.as_str()).collect();
        texts.sort();
        assert_eq!(texts, ["あちら", "こちら"]);
    }

    #[test]
    fn merge_sorts_newest_first_current_wins_ties() {
        let merged = merge_histories(
            vec![item("a", "現在", 100)],
            vec![item("b", "取込", 100), item("c", "最新", 300)],
        );
        let ids: Vec<&str> = merged.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["c", "a", "b"]);
    }

    #[test]
    fn merge_respects_history_limit_and_pin_exemption() {
        let current: Vec<HistoryItem> = (0..crate::core::history::MAX_HISTORY)
            .map(|i| item(&format!("t{i}"), &format!("text-{i}"), (crate::core::history::MAX_HISTORY - i) as i64))
            .collect();
        let mut pin = item("pin", "定型文", crate::core::history::MAX_HISTORY as i64 + 2);
        pin.pinned = true;
        let incoming = vec![pin, item("new", "新規", crate::core::history::MAX_HISTORY as i64 + 1)];
        let merged = merge_histories(current, incoming);
        assert_eq!(merged.len(), crate::core::history::MAX_HISTORY + 1);
        assert!(merged.iter().any(|i| i.id == "pin"));
        assert!(!merged
            .iter()
            .any(|i| i.id == format!("t{}", crate::core::history::MAX_HISTORY - 1)));
    }
}
