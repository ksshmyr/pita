//! Windows の secret 形式の判定（内容を読む前に形式だけで捨てる）。
//! 現行 Tauri 版 `src-tauri/src/clipboard_secret.rs` の移植（判定仕様は同一）。
//!
//! パスワードマネージャー等は、コピー時に以下のクリップボード形式を
//! 付けて「履歴に残すな」と意思表示する。Tauri の clipboard-manager
//! プラグインは形式情報を渡さないため、ここで Win32 API を直に読む。
//!
//! - `ExcludeClipboardContentFromMonitorProcessing`: 存在自体で除外。
//!   監視ツールは内容を処理するな、という形式。
//! - `Clipboard Viewer Ignore`: 存在自体で除外（旧来の慣習形式）。
//! - `CanIncludeInClipboardHistory`: DWORD。0 のとき除外、非0は履歴可。
//! - `CanUploadToCloudClipboard`: DWORD。0 は「クラウド同期だけ拒否」で、
//!   ローカル履歴は可という意思表示。pita はローカル保存のみで
//!   アップロードしないため、これ単独では除外しない（履歴も拒否する
//!   アプリは `CanIncludeInClipboardHistory=0` や上記2形式も併せて付ける）。
//!
//! 判定は純粋関数 `is_secret` に切り出し、形式の収集（Win32）とは分ける。
//! 内容（テキスト・画像）は一切読まない。読むのは DWORD 形式の値だけ。

/// DWORD を持つ形式（CanIncludeInClipboardHistory 等）の観測結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DwordFormat {
  /// 形式自体が付いていない
  #[default]
  Absent,
  /// 形式が付き、DWORD 値を読めた
  Value(u32),
  /// 形式は付いているが値を読めなかった（開けない・サイズ不足等）。
  /// 意思表示があるのに確認できない場合は安全側に倒す。
  Unreadable,
}

/// secret 判定に使う形式の観測結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SecretFormats {
  pub exclude_from_monitor_processing: bool,
  pub clipboard_viewer_ignore: bool,
  pub can_include_in_clipboard_history: DwordFormat,
  pub can_upload_to_cloud_clipboard: DwordFormat,
}

/// このクリップボード内容を記録してはいけないか。
///
/// `CanUploadToCloudClipboard=0` 単独では除外しない（モジュール冒頭参照）。
/// `CanIncludeInClipboardHistory` が付いているのに読めない場合は、
/// 履歴拒否の意思表示かもしれないので除外する（fail closed）。
pub fn is_secret(formats: &SecretFormats) -> bool {
  formats.exclude_from_monitor_processing
    || formats.clipboard_viewer_ignore
    || matches!(
      formats.can_include_in_clipboard_history,
      DwordFormat::Value(0) | DwordFormat::Unreadable
    )
}

/// 現在のクリップボードが secret 形式か。内容は読まない。
/// Windows 以外にはこの形式が無いので常に false。
#[cfg(not(target_os = "windows"))]
pub fn current_clipboard_is_secret() -> bool {
  false
}

#[cfg(target_os = "windows")]
pub use windows_impl::current_clipboard_is_secret;

#[cfg(target_os = "windows")]
mod windows_impl {
  use super::{is_secret, DwordFormat, SecretFormats};
  use windows::core::PCWSTR;
  use windows::Win32::Foundation::HGLOBAL;
  use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
  };
  use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};

  /// 形式名からIDを引く。同じ名前は常に同じIDになる。
  /// 登録に失敗すると 0 が返り、その形式は「付いていない」扱いになる
  /// （名前は固定で正しいため、通常は起こらない）。
  fn format_id(name: PCWSTR) -> u32 {
    unsafe { RegisterClipboardFormatW(name) }
  }

  fn is_available(format: u32) -> bool {
    format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok()
  }

  /// 開いたクリップボードを確実に閉じるためのガード。
  struct OpenClipboardGuard;

  impl Drop for OpenClipboardGuard {
    fn drop(&mut self) {
      unsafe {
        let _ = CloseClipboard();
      }
    }
  }

  /// コピー直後は所有元アプリがクリップボードを掴んでいることがあるため、
  /// 短く数回だけ再試行する。
  fn open_clipboard() -> Option<OpenClipboardGuard> {
    for attempt in 0..5 {
      if unsafe { OpenClipboard(None) }.is_ok() {
        return Some(OpenClipboardGuard);
      }
      if attempt < 4 {
        std::thread::sleep(std::time::Duration::from_millis(10));
      }
    }
    None
  }

  /// DWORD 形式の値を読む。クリップボードを開いた状態で呼ぶこと。
  /// 形式が付いていることは呼び出し側で確認済みとする。
  fn read_dword(format: u32) -> DwordFormat {
    let handle = match unsafe { GetClipboardData(format) } {
      Ok(handle) => HGLOBAL(handle.0),
      // 遅延レンダリングの失敗等。形式はあるのに値が取れない
      Err(_) => return DwordFormat::Unreadable,
    };
    if unsafe { GlobalSize(handle) } < std::mem::size_of::<u32>() {
      return DwordFormat::Unreadable;
    }
    let ptr = unsafe { GlobalLock(handle) };
    if ptr.is_null() {
      return DwordFormat::Unreadable;
    }
    // DWORD は4バイト境界を保証されないため unaligned で読む
    let value = unsafe { std::ptr::read_unaligned(ptr as *const u32) };
    unsafe {
      // ロック数が0に戻ると FALSE が返ることがあるが、エラーではない
      let _ = GlobalUnlock(handle);
    }
    DwordFormat::Value(value)
  }

  /// 現在のクリップボードの secret 形式を観測する。内容は読まない。
  fn collect_formats() -> SecretFormats {
    let exclude_id = format_id(windows::core::w!(
      "ExcludeClipboardContentFromMonitorProcessing"
    ));
    let viewer_ignore_id = format_id(windows::core::w!("Clipboard Viewer Ignore"));
    let can_include_id = format_id(windows::core::w!("CanIncludeInClipboardHistory"));
    let can_upload_id = format_id(windows::core::w!("CanUploadToCloudClipboard"));

    let mut formats = SecretFormats {
      exclude_from_monitor_processing: is_available(exclude_id),
      clipboard_viewer_ignore: is_available(viewer_ignore_id),
      ..Default::default()
    };
    // 存在自体で除外が確定する場合は、クリップボードを開かない
    // （通常コピーでも開かずに済み、所有元と競合しない）。
    if formats.exclude_from_monitor_processing || formats.clipboard_viewer_ignore {
      return formats;
    }

    let can_include_present = is_available(can_include_id);
    let can_upload_present = is_available(can_upload_id);
    if !can_include_present && !can_upload_present {
      return formats;
    }

    // DWORD の値が要るときだけ開く
    match open_clipboard() {
      Some(_guard) => {
        if can_include_present {
          formats.can_include_in_clipboard_history = read_dword(can_include_id);
        }
        if can_upload_present {
          formats.can_upload_to_cloud_clipboard = read_dword(can_upload_id);
        }
      }
      None => {
        // 開けない間は値を確認できない。履歴可否の形式が付いているなら
        // is_secret 側で安全側（除外）に倒れる
        if can_include_present {
          formats.can_include_in_clipboard_history = DwordFormat::Unreadable;
        }
        if can_upload_present {
          formats.can_upload_to_cloud_clipboard = DwordFormat::Unreadable;
        }
      }
    }
    formats
  }

  pub fn current_clipboard_is_secret() -> bool {
    // 観測中にクリップボードが差し替わると、2つの内容の形式が混ざる。
    // シーケンス番号が変わったら観測し直し、それでも安定しなければ
    // この1回は安全側に倒す（次の変化で改めて判定される）。
    for _ in 0..3 {
      let before = unsafe { GetClipboardSequenceNumber() };
      let formats = collect_formats();
      let after = unsafe { GetClipboardSequenceNumber() };
      if before == after {
        return is_secret(&formats);
      }
    }
    true
  }
}

#[cfg(test)]
mod tests {
  use super::{is_secret, DwordFormat, SecretFormats};

  fn formats() -> SecretFormats {
    SecretFormats::default()
  }

  #[test]
  fn no_secret_formats_is_recordable() {
    assert!(!is_secret(&formats()));
  }

  #[test]
  fn exclude_from_monitor_processing_presence_is_secret() {
    let mut f = formats();
    f.exclude_from_monitor_processing = true;
    assert!(is_secret(&f));
  }

  #[test]
  fn clipboard_viewer_ignore_presence_is_secret() {
    let mut f = formats();
    f.clipboard_viewer_ignore = true;
    assert!(is_secret(&f));
  }

  #[test]
  fn can_include_in_history_zero_is_secret() {
    let mut f = formats();
    f.can_include_in_clipboard_history = DwordFormat::Value(0);
    assert!(is_secret(&f));
  }

  #[test]
  fn can_include_in_history_nonzero_is_recordable() {
    for value in [1, 2, u32::MAX] {
      let mut f = formats();
      f.can_include_in_clipboard_history = DwordFormat::Value(value);
      assert!(!is_secret(&f), "value={value}");
    }
  }

  #[test]
  fn can_include_in_history_unreadable_is_secret() {
    // 履歴可否の意思表示があるのに値を確認できない場合は安全側
    let mut f = formats();
    f.can_include_in_clipboard_history = DwordFormat::Unreadable;
    assert!(is_secret(&f));
  }

  #[test]
  fn can_upload_to_cloud_zero_alone_is_recordable() {
    // クラウド同期だけの拒否。pita はローカル保存のみなので記録してよい
    let mut f = formats();
    f.can_upload_to_cloud_clipboard = DwordFormat::Value(0);
    assert!(!is_secret(&f));
  }

  #[test]
  fn can_upload_to_cloud_unreadable_alone_is_recordable() {
    let mut f = formats();
    f.can_upload_to_cloud_clipboard = DwordFormat::Unreadable;
    assert!(!is_secret(&f));
  }

  #[test]
  fn history_allowed_but_cloud_denied_is_recordable() {
    let mut f = formats();
    f.can_include_in_clipboard_history = DwordFormat::Value(1);
    f.can_upload_to_cloud_clipboard = DwordFormat::Value(0);
    assert!(!is_secret(&f));
  }

  #[test]
  fn presence_format_wins_over_history_allowed() {
    let mut f = formats();
    f.exclude_from_monitor_processing = true;
    f.can_include_in_clipboard_history = DwordFormat::Value(1);
    assert!(is_secret(&f));
  }

  #[test]
  fn password_manager_combination_is_secret() {
    // 典型的なパスワードマネージャーは複数を併せて付ける
    let f = SecretFormats {
      exclude_from_monitor_processing: true,
      clipboard_viewer_ignore: true,
      can_include_in_clipboard_history: DwordFormat::Value(0),
      can_upload_to_cloud_clipboard: DwordFormat::Value(0),
    };
    assert!(is_secret(&f));
  }
}
