//! 配色（ライト／ダーク／Windows ハイコントラスト）の純粋部分。
//!
//! Tauri 版は `prefers-color-scheme` で OS 追従のみだった。native 版は
//! 設定 `theme`（system / light / dark、既定 system）で手動固定もできる。
//! OS の現在値（レジストリ AppsUseLightTheme）とハイコントラスト判定
//! （SPI_GETHIGHCONTRAST / GetSysColor）はシェル側（main.rs）が読み、
//! ここは「どの配色を使うか」だけを決める。Linux でもテストできる。
//!
//! 墨色と生成りの世界観はダークでも保つ: 地は墨寄りの暖色黒、
//! 文字は生成り。主操作ボタンはライトでは墨地・生成り文字、
//! ダークでは生成り地・墨文字に反転する（accent / on_accent）。
//!
//! ハイコントラスト（forced-colors 相当）では自前配色を捨て、
//! システム色だけを使う。選択行は面の色ではなく Highlight の
//! 枠線で示す（Tauri 版の `@media (forced-colors: active)` と同じ方針）。

use crate::settings::ThemeMode;

/// RGB。COLORREF への変換はシェル側。
pub type Rgb = (u8, u8, u8);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Palette {
    /// ウィンドウ地
    pub bg: Rgb,
    /// リスト・入力欄の地
    pub surface: Rgb,
    /// ホバー行・ホバーボタンの地
    pub hover: Rgb,
    /// 本文文字
    pub text: Rgb,
    /// メタ情報・ラベル等の弱い文字
    pub muted: Rgb,
    /// 1px 枠・行の区切り
    pub border: Rgb,
    /// 主操作の地・選択バーの色（ライト=墨、ダーク=生成り、HC=Highlight）
    pub accent: Rgb,
    /// accent の上に載る文字
    pub on_accent: Rgb,
    /// カーソル行・まとめ選択行の地
    pub selected: Rgb,
    /// ダーク配色か（タイトルバー・スクロールバーの追随判定用）
    pub dark: bool,
    /// ハイコントラスト配色か（選択を枠線で示す等の分岐用）
    pub forced_colors: bool,
}

/// 既存 UI v3（墨色と生成り・ライト）。従来の定数そのまま。
pub const LIGHT: Palette = Palette {
    bg: (0xef, 0xe9, 0xdb),
    surface: (0xfb, 0xf8, 0xf1),
    hover: (0xf4, 0xee, 0xdf),
    text: (0x26, 0x22, 0x1c),
    muted: (0x57, 0x50, 0x46),
    border: (0xd6, 0xcd, 0xb8),
    accent: (0x26, 0x22, 0x1c),
    on_accent: (0xfb, 0xf8, 0xf1),
    selected: (0xe9, 0xdf, 0xc6),
    dark: false,
    forced_colors: false,
};

/// ダーク。地は Tauri 版 body ダーク (#1b1915) に寄せ、文字は生成り。
/// muted は selected 地の上でも WCAG AA（4.5:1）を満たす明るさにした
/// （テストで検証）。
pub const DARK: Palette = Palette {
    bg: (0x1b, 0x19, 0x15),
    surface: (0x26, 0x22, 0x1c),
    hover: (0x2f, 0x2a, 0x21),
    text: (0xef, 0xe9, 0xdb),
    muted: (0xc9, 0xbe, 0xa8),
    border: (0x55, 0x4d, 0x3d),
    accent: (0xef, 0xe9, 0xdb),
    on_accent: (0x1b, 0x19, 0x15),
    selected: (0x3d, 0x36, 0x27),
    dark: true,
    forced_colors: false,
};

/// ハイコントラスト時のシステム色（GetSysColor の値）。
/// シェル側が COLOR_WINDOW 等から詰める。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ForcedColors {
    pub window: Rgb,
    pub window_text: Rgb,
    pub highlight: Rgb,
    pub highlight_text: Rgb,
    pub gray_text: Rgb,
}

impl ForcedColors {
    pub fn palette(self) -> Palette {
        // 選択行の地は window のままにして、枠線（accent=Highlight）で示す。
        // 地を Highlight にすると本文文字（window_text）が読めなくなる
        // テーマがあるため。
        Palette {
            bg: self.window,
            surface: self.window,
            hover: self.window,
            text: self.window_text,
            muted: self.gray_text,
            border: self.window_text,
            accent: self.highlight,
            on_accent: self.highlight_text,
            selected: self.window,
            // タイトルバーは OS がハイコントラスト色で描くので追随不要
            dark: false,
            forced_colors: true,
        }
    }
}

/// 設定と OS の状態から使う配色を決める。
/// ハイコントラストは設定より優先する（OS のアクセシビリティ設定が最優先）。
pub fn resolve(mode: ThemeMode, os_dark: bool, forced: Option<ForcedColors>) -> Palette {
    if let Some(forced) = forced {
        return forced.palette();
    }
    let dark = match mode {
        ThemeMode::System => os_dark,
        ThemeMode::Light => false,
        ThemeMode::Dark => true,
    };
    if dark {
        DARK
    } else {
        LIGHT
    }
}

/// WCAG 2.x のコントラスト比。配色テスト用。
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    fn luminance(c: Rgb) -> f64 {
        fn channel(v: u8) -> f64 {
            let v = v as f64 / 255.0;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(c.0) + 0.7152 * channel(c.1) + 0.0722 * channel(c.2)
    }
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_follows_os_and_manual_overrides() {
        assert_eq!(resolve(ThemeMode::System, false, None), LIGHT);
        assert_eq!(resolve(ThemeMode::System, true, None), DARK);
        assert_eq!(resolve(ThemeMode::Light, true, None), LIGHT);
        assert_eq!(resolve(ThemeMode::Dark, false, None), DARK);
    }

    #[test]
    fn forced_colors_win_over_setting_and_os() {
        let forced = ForcedColors {
            window: (0, 0, 0),
            window_text: (255, 255, 255),
            highlight: (0, 255, 255),
            highlight_text: (0, 0, 0),
            gray_text: (160, 160, 160),
        };
        for mode in [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark] {
            let palette = resolve(mode, true, Some(forced));
            assert!(palette.forced_colors);
            assert_eq!(palette.bg, forced.window);
            assert_eq!(palette.text, forced.window_text);
            assert_eq!(palette.accent, forced.highlight);
            assert_eq!(palette.on_accent, forced.highlight_text);
            // 選択行の地は window（文字が読める）。示し方は枠線
            assert_eq!(palette.selected, forced.window);
        }
    }

    #[test]
    fn light_and_dark_text_meet_wcag_aa() {
        for palette in [LIGHT, DARK] {
            for ground in [
                palette.bg,
                palette.surface,
                palette.hover,
                palette.selected,
            ] {
                assert!(
                    contrast_ratio(palette.text, ground) >= 4.5,
                    "text on {ground:?}: {}",
                    contrast_ratio(palette.text, ground)
                );
                assert!(
                    contrast_ratio(palette.muted, ground) >= 4.5,
                    "muted on {ground:?}: {}",
                    contrast_ratio(palette.muted, ground)
                );
            }
            assert!(contrast_ratio(palette.on_accent, palette.accent) >= 4.5);
        }
    }

    #[test]
    fn contrast_ratio_known_values() {
        assert!((contrast_ratio((0, 0, 0), (255, 255, 255)) - 21.0).abs() < 0.01);
        assert!((contrast_ratio((255, 255, 255), (255, 255, 255)) - 1.0).abs() < 0.001);
    }
}
