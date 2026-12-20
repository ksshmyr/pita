//! DIB ⇔ PNG (data URL) 変換。画像履歴の再起動後保持のための変換境界。
//!
//! シェル (`model::Item`) は画像を DIB バイト列 (BITMAPINFOHEADER + ビット、
//! CF_DIB / CF_DIBV5) で保持し、保存形式 (`core` / `storage`、Tauri 版互換) は
//! PNG data URL (`data:image/png;base64,...`) である。このモジュールはその
//! 相互変換だけを担う純粋ロジックで、Windows 依存を持たない
//! (Linux でも `cargo test --lib` で検証できる)。
//!
//! 依存クレートは追加しない。PNG の CRC32 / Adler-32、zlib の deflate 圧縮
//! (LZ77 + 固定 Huffman。圧縮できない場合は stored blocks) と inflate
//! (stored / 固定 Huffman / 動的 Huffman) は自前実装。base64 だけ既存依存の
//! `base64` クレートを使う。stored blocks のみだとスクリーンショット級の
//! 画像は data URL 上限 (`storage::MAX_IMAGE_ITEM_CHARS`) を超えて保存から
//! 落ちるため、圧縮は必須と判断した。
//!
//! 対応範囲:
//! - DIB 読み: 24/32bpp、BI_RGB / BI_BITFIELDS、bottom-up / top-down、
//!   ヘッダ 40 (BITMAPINFOHEADER) 〜 124 (BITMAPV5HEADER)。
//! - DIB 書き: 32bpp BI_RGB、40 バイトヘッダ、bottom-up (CF_DIB として
//!   そのままクリップボードへ戻せる形)。
//! - PNG 読み: カラータイプ 0 (グレースケール) / 2 (RGB) / 3 (パレット) /
//!   4 (グレースケール+α) / 6 (RGBA)、ビット深度 1/2/4/8/16、
//!   Adam7 インターレース、PLTE / tRNS。全チャンクの CRC を検証する。
//!   Tauri 版が canvas `toDataURL('image/png')` で作る PNG と、本モジュールが
//!   書く PNG の双方を読めることが目的で、それ以外の PNG も上記範囲なら読める。
//! - PNG 書き: 8bit、α が全て不透明なら RGB (タイプ2)、そうでなければ
//!   RGBA (タイプ6)。行フィルタは行ごとに推定誤差最小のものを選ぶ。
//!
//! α の扱い (DIB): 32bpp BI_RGB では α バイトが未初期化 (全て 0) のまま
//! 渡されることが多いため、「α が全ピクセル 0 なら不透明」とみなす。
//! ただし BITMAPV3HEADER 以降 (ヘッダ 56 バイト以上) で α マスクが明示
//! されている場合は α をそのまま信じる (全透明も保持される)。
//!
//! 壊れた入力・上限超過ではパニックせず [`PngError`] を返す。確保する
//! メモリは寸法・画素数・展開後サイズの上限で先に弾く。

use std::fmt;

use base64::Engine;

/// 幅・高さそれぞれの上限。
pub const MAX_IMAGE_WIDTH: u32 = 16_384;
pub const MAX_IMAGE_HEIGHT: u32 = 16_384;
/// 総画素数の上限 (8K = 7680×4320 ≒ 33.2M が収まる値)。RGBA で 128MiB。
pub const MAX_IMAGE_PIXELS: u64 = 33_554_432;
/// PNG バイト列の上限。
pub const MAX_PNG_BYTES: usize = 16 * 1024 * 1024;
/// PNG data URL の文字数上限。`storage::MAX_IMAGE_ITEM_CHARS` と同値に
/// 保つこと (保存側で落とされる前に、ここでエラーとして知らせるため)。
pub const MAX_DATA_URL_CHARS: usize = 16 * 1024 * 1024;
/// DIB バイト列の上限 (最大画素数 × 4 バイト + ヘッダ等の余裕)。
pub const MAX_DIB_BYTES: usize = (MAX_IMAGE_PIXELS as usize) * 4 + 1024 * 1024;
/// PNG の IDAT 展開後 (フィルタ込み生データ) の上限。16bit 画像の
/// 展開爆弾をここで止める (8bit RGBA の最大画素数では約 128MiB)。
pub const MAX_DECOMPRESSED_BYTES: usize = 160 * 1024 * 1024;

/// data URL の接頭辞 (Tauri 版 canvas が生成する形)。
pub const PNG_DATA_URL_PREFIX: &str = "data:image/png;base64,";

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// 変換の失敗。呼び出し側は「その画像項目を諦める」判断に使えばよい。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PngError {
    /// 寸法・画素数・バイト数の上限超過。
    TooLarge,
    /// DIB として壊れている (切り捨て、寸法不正、マスク不正など)。
    InvalidDib(&'static str),
    /// PNG として壊れている (CRC 不一致、切り捨て、zlib 破損など)。
    InvalidPng(&'static str),
    /// 形式自体は分かるが対応していない (bpp、圧縮方式、カラータイプ等)。
    Unsupported(&'static str),
    /// RGBA 画像そのものが不正 (寸法 0、画素バッファ長不一致)。
    InvalidImage(&'static str),
    /// data URL の接頭辞・base64 が不正。
    InvalidDataUrl,
}

impl fmt::Display for PngError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PngError::TooLarge => write!(f, "画像が上限を超えています"),
            PngError::InvalidDib(msg) => write!(f, "DIB が不正です: {msg}"),
            PngError::InvalidPng(msg) => write!(f, "PNG が不正です: {msg}"),
            PngError::Unsupported(msg) => write!(f, "未対応の形式です: {msg}"),
            PngError::InvalidImage(msg) => write!(f, "画像が不正です: {msg}"),
            PngError::InvalidDataUrl => write!(f, "PNG data URL が不正です"),
        }
    }
}

impl std::error::Error for PngError {}

pub type Result<T> = std::result::Result<T, PngError>;

/// RGBA 8bit/チャンネル、top-down (先頭行が画像の上端)、行パディング無し。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    /// 長さは `width * height * 4`。
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Self> {
        let image = RgbaImage {
            width,
            height,
            pixels,
        };
        image.validate()?;
        Ok(image)
    }

    fn validate(&self) -> Result<()> {
        check_dimensions(self.width, self.height)?;
        let expected = (self.width as u64) * (self.height as u64) * 4;
        if self.pixels.len() as u64 != expected {
            return Err(PngError::InvalidImage("画素バッファの長さが寸法と一致しません"));
        }
        Ok(())
    }
}

fn check_dimensions(width: u32, height: u32) -> Result<()> {
    if width == 0 || height == 0 {
        return Err(PngError::InvalidImage("幅・高さが 0 です"));
    }
    if width > MAX_IMAGE_WIDTH
        || height > MAX_IMAGE_HEIGHT
        || (width as u64) * (height as u64) > MAX_IMAGE_PIXELS
    {
        return Err(PngError::TooLarge);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 公開 API: DIB ⇔ RGBA ⇔ PNG ⇔ data URL
// ---------------------------------------------------------------------------

/// DIB (24/32bpp) を RGBA へ。詳細はモジュール冒頭の α の扱いを参照。
pub fn dib_to_rgba(dib: &[u8]) -> Result<RgbaImage> {
    parse_dib(dib)
}

/// RGBA を 32bpp BI_RGB DIB (40 バイトヘッダ、bottom-up) へ。
/// クリップボード形式は CF_DIB (8) として戻す想定。
pub fn rgba_to_dib(image: &RgbaImage) -> Result<Vec<u8>> {
    image.validate()?;
    let (width, height) = (image.width, image.height);
    let row_bytes = (width as usize) * 4;
    let bits_len = row_bytes * (height as usize);
    let mut dib = Vec::with_capacity(40 + bits_len);
    // BITMAPINFOHEADER
    dib.extend_from_slice(&40u32.to_le_bytes()); // biSize
    dib.extend_from_slice(&(width as i32).to_le_bytes()); // biWidth
    dib.extend_from_slice(&(height as i32).to_le_bytes()); // biHeight (正 = bottom-up)
    dib.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    dib.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib.extend_from_slice(&(bits_len as u32).to_le_bytes()); // biSizeImage
    dib.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    dib.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    dib.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant
    // bottom-up: 最下行から BGRA で書く
    for y in (0..height as usize).rev() {
        let row = &image.pixels[y * row_bytes..(y + 1) * row_bytes];
        for px in row.chunks_exact(4) {
            dib.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
    }
    Ok(dib)
}

/// RGBA を PNG バイト列へ。
pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>> {
    image.validate()?;
    let channels: usize = if image.pixels.chunks_exact(4).all(|px| px[3] == 0xFF) {
        3
    } else {
        4
    };
    let color_type: u8 = if channels == 3 { 2 } else { 6 };
    let filtered = filter_rows(image, channels);
    let idat = zlib_compress(&filtered);

    let mut png = Vec::with_capacity(idat.len() + 57);
    png.extend_from_slice(&PNG_SIGNATURE);
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&image.width.to_be_bytes());
    ihdr.extend_from_slice(&image.height.to_be_bytes());
    ihdr.extend_from_slice(&[8, color_type, 0, 0, 0]); // 深度8, 圧縮0, フィルタ0, 非インターレース
    write_chunk(&mut png, b"IHDR", &ihdr);
    // IDAT は 64KiB ごとに分割する (1 チャンクでも仕様上は問題ないが、
    // 読み手が逐次処理しやすい形にしておく)
    for part in idat.chunks(65_536) {
        write_chunk(&mut png, b"IDAT", part);
    }
    write_chunk(&mut png, b"IEND", &[]);
    if png.len() > MAX_PNG_BYTES {
        return Err(PngError::TooLarge);
    }
    Ok(png)
}

/// PNG バイト列を RGBA へ。
pub fn decode_png(png: &[u8]) -> Result<RgbaImage> {
    parse_png(png)
}

/// DIB を PNG バイト列へ。
pub fn dib_to_png(dib: &[u8]) -> Result<Vec<u8>> {
    encode_png(&dib_to_rgba(dib)?)
}

/// PNG バイト列を 32bpp DIB へ。
pub fn png_to_dib(png: &[u8]) -> Result<Vec<u8>> {
    rgba_to_dib(&decode_png(png)?)
}

/// PNG バイト列を data URL へ。保存上限を超える場合は [`PngError::TooLarge`]。
pub fn png_to_data_url(png: &[u8]) -> Result<String> {
    if png.len() > MAX_PNG_BYTES {
        return Err(PngError::TooLarge);
    }
    let mut url = String::with_capacity(PNG_DATA_URL_PREFIX.len() + png.len() * 4 / 3 + 4);
    url.push_str(PNG_DATA_URL_PREFIX);
    url.push_str(&base64::engine::general_purpose::STANDARD.encode(png));
    if url.len() > MAX_DATA_URL_CHARS {
        return Err(PngError::TooLarge);
    }
    Ok(url)
}

/// data URL から PNG バイト列を取り出す。接頭辞は大文字小文字を区別しない。
/// PNG 本体の妥当性は署名までしか見ない (完全な検証は [`decode_png`])。
pub fn data_url_to_png(url: &str) -> Result<Vec<u8>> {
    if url.len() > MAX_DATA_URL_CHARS {
        return Err(PngError::TooLarge);
    }
    let prefix = url
        .get(..PNG_DATA_URL_PREFIX.len())
        .ok_or(PngError::InvalidDataUrl)?;
    if !prefix.eq_ignore_ascii_case(PNG_DATA_URL_PREFIX) {
        return Err(PngError::InvalidDataUrl);
    }
    let payload = &url[PNG_DATA_URL_PREFIX.len()..];
    let png = base64::engine::general_purpose::STANDARD
        .decode(payload)
        .map_err(|_| PngError::InvalidDataUrl)?;
    if png.len() > MAX_PNG_BYTES {
        return Err(PngError::TooLarge);
    }
    if !png.starts_with(&PNG_SIGNATURE) {
        return Err(PngError::InvalidDataUrl);
    }
    Ok(png)
}

/// DIB を保存形式の PNG data URL へ (保存経路用)。
/// 上限超過時は [`PngError::TooLarge`]。呼び出し側はその項目の保存を
/// 諦め、メモリ上の DIB は保持し続けること。
pub fn dib_to_png_data_url(dib: &[u8]) -> Result<String> {
    png_to_data_url(&dib_to_png(dib)?)
}

/// 保存済み PNG data URL を RGBA へ (読み込み経路用。寸法も取れる)。
pub fn png_data_url_to_rgba(url: &str) -> Result<RgbaImage> {
    decode_png(&data_url_to_png(url)?)
}

/// 保存済み PNG data URL を 32bpp DIB へ (読み込み経路用)。
/// クリップボード形式は CF_DIB (8) として扱うこと。
pub fn png_data_url_to_dib(url: &str) -> Result<Vec<u8>> {
    rgba_to_dib(&png_data_url_to_rgba(url)?)
}

// ---------------------------------------------------------------------------
// DIB 読み取り
// ---------------------------------------------------------------------------

fn le_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    bytes
        .get(offset..offset + 2)
        .map(|s| u16::from_le_bytes([s[0], s[1]]))
}

fn le_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes
        .get(offset..offset + 4)
        .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn le_i32(bytes: &[u8], offset: usize) -> Option<i32> {
    le_u32(bytes, offset).map(|v| v as i32)
}

/// ビットマスクで切り出したフィールドを 8bit へ伸縮する。
/// マスクは連続ビットであることを呼び出し側で検証済みとする。
fn mask_to_8(value: u32, mask: u32) -> u8 {
    let shift = mask.trailing_zeros();
    let bits = mask.count_ones();
    let field = (value & mask) >> shift;
    if bits >= 8 {
        (field >> (bits - 8)) as u8
    } else {
        let max = (1u32 << bits) - 1;
        (field * 255 / max) as u8
    }
}

fn mask_is_contiguous(mask: u32) -> bool {
    if mask == 0 {
        return false;
    }
    let shifted = mask >> mask.trailing_zeros();
    // 2^n - 1 の形か
    shifted & (shifted + 1) == 0
}

fn parse_dib(dib: &[u8]) -> Result<RgbaImage> {
    if dib.len() > MAX_DIB_BYTES {
        return Err(PngError::TooLarge);
    }
    if dib.len() < 40 {
        return Err(PngError::InvalidDib("BITMAPINFOHEADER より短い"));
    }
    let header_size = le_u32(dib, 0).unwrap() as usize;
    if header_size < 40 {
        // BITMAPCOREHEADER (12) 等はクリップボードではまず来ない
        return Err(PngError::Unsupported("BITMAPINFOHEADER 未満の DIB ヘッダ"));
    }
    if header_size > dib.len() {
        return Err(PngError::InvalidDib("ヘッダサイズが全体より大きい"));
    }
    let width = le_i32(dib, 4).unwrap();
    let height_signed = le_i32(dib, 8).unwrap();
    if width <= 0 || height_signed == 0 {
        return Err(PngError::InvalidDib("幅・高さが不正"));
    }
    let top_down = height_signed < 0;
    let width = width as u32;
    let height = height_signed.unsigned_abs();
    check_dimensions(width, height)?;
    let planes = le_u16(dib, 12).unwrap();
    if planes != 1 {
        return Err(PngError::InvalidDib("biPlanes が 1 でない"));
    }
    let bit_count = le_u16(dib, 14).unwrap();
    if bit_count != 24 && bit_count != 32 {
        return Err(PngError::Unsupported("24/32bpp 以外の DIB"));
    }
    let compression = le_u32(dib, 16).unwrap();
    if compression != 0 && compression != 3 {
        // 0 = BI_RGB, 3 = BI_BITFIELDS。RLE 等は対象外
        return Err(PngError::Unsupported("BI_RGB / BI_BITFIELDS 以外の DIB 圧縮"));
    }
    let colors_used = le_u32(dib, 32).unwrap() as usize;

    // チャンネルマスクの決定。
    // - ヘッダ 52 バイト以上 (V2 以降): マスクはヘッダ内 (offset 40..)。
    //   56 バイト以上 (V3 以降) は α マスクもヘッダ内にある。
    // - ヘッダ 40 + BI_BITFIELDS: ヘッダ直後に RGB マスク 3 つ。
    // - それ以外 (BI_RGB): 既定の BGR(A) 配置。α は未初期化の可能性あり。
    let mut masks = [0x00FF_0000u32, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000];
    let mut alpha_mask_present = bit_count == 32;
    let mut alpha_trusted = false;
    let mut extra_mask_bytes = 0usize;
    if header_size >= 52 {
        let header_masks = [
            le_u32(dib, 40).unwrap_or(0),
            le_u32(dib, 44).unwrap_or(0),
            le_u32(dib, 48).unwrap_or(0),
        ];
        if header_masks.iter().any(|&m| m != 0) {
            masks[0] = header_masks[0];
            masks[1] = header_masks[1];
            masks[2] = header_masks[2];
            if header_size >= 56 {
                masks[3] = le_u32(dib, 52).unwrap_or(0);
                alpha_mask_present = masks[3] != 0;
                alpha_trusted = alpha_mask_present;
            } else {
                alpha_mask_present = false;
            }
        }
        // マスクが全て 0 のヘッダは BI_RGB の既定配置として扱う
    } else if compression == 3 {
        masks[0] = le_u32(dib, 40).ok_or(PngError::InvalidDib("ビットフィールドマスクが無い"))?;
        masks[1] = le_u32(dib, 44).ok_or(PngError::InvalidDib("ビットフィールドマスクが無い"))?;
        masks[2] = le_u32(dib, 48).ok_or(PngError::InvalidDib("ビットフィールドマスクが無い"))?;
        alpha_mask_present = false;
        extra_mask_bytes = 12;
    }
    if bit_count == 24 {
        alpha_mask_present = false;
        alpha_trusted = false;
    }
    for (i, &mask) in masks.iter().enumerate() {
        if i == 3 && !alpha_mask_present {
            continue;
        }
        if !mask_is_contiguous(mask) {
            return Err(PngError::InvalidDib("チャンネルマスクが不正"));
        }
    }
    if masks[0] & masks[1] != 0 || masks[0] & masks[2] != 0 || masks[1] & masks[2] != 0 {
        return Err(PngError::InvalidDib("チャンネルマスクが重なっている"));
    }
    if alpha_mask_present
        && (masks[3] & masks[0] != 0 || masks[3] & masks[1] != 0 || masks[3] & masks[2] != 0)
    {
        return Err(PngError::InvalidDib("チャンネルマスクが重なっている"));
    }

    // ビット開始位置: ヘッダ + (40 バイトヘッダのマスク) + カラーテーブル。
    // clipboard_io::dib_bits_offset と同じ数え方に揃える。
    let bits_offset = header_size
        .checked_add(extra_mask_bytes)
        .and_then(|v| v.checked_add(colors_used.checked_mul(4)?))
        .ok_or(PngError::TooLarge)?;
    // 行ストライドは 4 バイト境界へ切り上げ
    let stride = (((width as u64) * (bit_count as u64) + 31) / 32 * 4) as usize;
    let bits_len = stride
        .checked_mul(height as usize)
        .ok_or(PngError::TooLarge)?;
    if bits_offset
        .checked_add(bits_len)
        .map_or(true, |end| end > dib.len())
    {
        return Err(PngError::InvalidDib("画素データが切り捨てられている"));
    }

    let bytes_per_pixel = (bit_count / 8) as usize;
    let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
    let mut all_alpha_zero = true;
    for y in 0..height as usize {
        let src_y = if top_down { y } else { height as usize - 1 - y };
        let row_start = bits_offset + src_y * stride;
        for x in 0..width as usize {
            let p = row_start + x * bytes_per_pixel;
            let mut value = 0u32;
            for i in 0..bytes_per_pixel {
                value |= (dib[p + i] as u32) << (8 * i);
            }
            let out = (y * width as usize + x) * 4;
            pixels[out] = mask_to_8(value, masks[0]);
            pixels[out + 1] = mask_to_8(value, masks[1]);
            pixels[out + 2] = mask_to_8(value, masks[2]);
            let alpha = if alpha_mask_present {
                mask_to_8(value, masks[3])
            } else {
                0xFF
            };
            if alpha != 0 {
                all_alpha_zero = false;
            }
            pixels[out + 3] = alpha;
        }
    }
    // BI_RGB の 32bpp で α が全て 0 なのは未初期化の典型。不透明とみなす。
    if alpha_mask_present && !alpha_trusted && all_alpha_zero {
        for px in pixels.chunks_exact_mut(4) {
            px[3] = 0xFF;
        }
    }
    Ok(RgbaImage {
        width,
        height,
        pixels,
    })
}

// ---------------------------------------------------------------------------
// PNG 書き込み (フィルタ選択)
// ---------------------------------------------------------------------------

fn paeth(a: i32, b: i32, c: i32) -> u8 {
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

/// 各行にフィルタ種別バイト + フィルタ済み行を並べた生データを作る。
/// フィルタは libpng 系の定石どおり「符号付きバイト絶対値和」最小のものを選ぶ。
fn filter_rows(image: &RgbaImage, channels: usize) -> Vec<u8> {
    let width = image.width as usize;
    let height = image.height as usize;
    let row_len = width * channels;
    let mut out = Vec::with_capacity((row_len + 1) * height);
    let mut best = vec![0u8; row_len];
    let mut candidate = vec![0u8; row_len];
    // RGB の場合は α を落とした行を先に作る
    let mut rgb_row = vec![0u8; row_len];
    let mut rgb_prev = vec![0u8; row_len];
    for y in 0..height {
        let (row, prev): (&[u8], Option<&[u8]>) = if channels == 4 {
            let start = y * row_len;
            let prev = if y == 0 {
                None
            } else {
                Some(&image.pixels[start - row_len..start])
            };
            (&image.pixels[start..start + row_len], prev)
        } else {
            std::mem::swap(&mut rgb_row, &mut rgb_prev);
            let src = &image.pixels[y * width * 4..(y + 1) * width * 4];
            for (dst, px) in rgb_row.chunks_exact_mut(3).zip(src.chunks_exact(4)) {
                dst.copy_from_slice(&px[..3]);
            }
            let prev = if y == 0 { None } else { Some(&rgb_prev[..]) };
            (&rgb_row[..], prev)
        };
        let mut best_filter = 0u8;
        let mut best_score = u64::MAX;
        for filter in 0..=4u8 {
            let mut score = 0u64;
            for i in 0..row_len {
                let a = if i >= channels { row[i - channels] } else { 0 };
                let b = prev.map_or(0, |p| p[i]);
                let c = if i >= channels {
                    prev.map_or(0, |p| p[i - channels])
                } else {
                    0
                };
                let predictor = match filter {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((a as u16 + b as u16) / 2) as u8,
                    _ => paeth(a as i32, b as i32, c as i32),
                };
                let byte = row[i].wrapping_sub(predictor);
                candidate[i] = byte;
                score += (byte as i8).unsigned_abs() as u64;
                if score >= best_score {
                    break; // 早期打ち切り (candidate は未完成でも捨てるだけ)
                }
            }
            if score < best_score {
                best_score = score;
                best_filter = filter;
                std::mem::swap(&mut best, &mut candidate);
                if best_score == 0 {
                    break;
                }
            }
        }
        out.push(best_filter);
        out.extend_from_slice(&best);
    }
    out
}

fn write_chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    let mut crc_data = Vec::with_capacity(4 + data.len());
    crc_data.extend_from_slice(kind);
    crc_data.extend_from_slice(data);
    png.extend_from_slice(&crc32(&crc_data).to_be_bytes());
}

// ---------------------------------------------------------------------------
// PNG 読み取り
// ---------------------------------------------------------------------------

struct Ihdr {
    width: u32,
    height: u32,
    bit_depth: u8,
    color_type: u8,
    interlace: u8,
}

impl Ihdr {
    fn channels(&self) -> usize {
        match self.color_type {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4, // 6
        }
    }
    fn bits_per_pixel(&self) -> usize {
        self.channels() * self.bit_depth as usize
    }
}

enum Trns {
    Palette(Vec<u8>),
    Gray(u16),
    Rgb(u16, u16, u16),
}

fn parse_png(png: &[u8]) -> Result<RgbaImage> {
    if png.len() > MAX_PNG_BYTES {
        return Err(PngError::TooLarge);
    }
    if !png.starts_with(&PNG_SIGNATURE) {
        return Err(PngError::InvalidPng("PNG 署名が無い"));
    }
    let mut pos = PNG_SIGNATURE.len();
    let mut ihdr: Option<Ihdr> = None;
    let mut palette: Option<Vec<u8>> = None;
    let mut trns: Option<Trns> = None;
    let mut idat: Vec<u8> = Vec::new();
    let mut seen_idat = false;
    let mut seen_iend = false;

    while pos < png.len() {
        // チャンク: 長さ4 + 種別4 + データ + CRC4
        if png.len() - pos < 12 {
            return Err(PngError::InvalidPng("チャンクが切り捨てられている"));
        }
        let length = u32::from_be_bytes([png[pos], png[pos + 1], png[pos + 2], png[pos + 3]])
            as usize;
        let kind: [u8; 4] = [png[pos + 4], png[pos + 5], png[pos + 6], png[pos + 7]];
        if !kind.iter().all(|b| b.is_ascii_alphabetic()) {
            return Err(PngError::InvalidPng("チャンク種別が不正"));
        }
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(length)
            .filter(|&end| end + 4 <= png.len())
            .ok_or(PngError::InvalidPng("チャンクが切り捨てられている"))?;
        let data = &png[data_start..data_end];
        let stored_crc = u32::from_be_bytes([
            png[data_end],
            png[data_end + 1],
            png[data_end + 2],
            png[data_end + 3],
        ]);
        let mut crc_data = Vec::with_capacity(4 + length);
        crc_data.extend_from_slice(&kind);
        crc_data.extend_from_slice(data);
        if crc32(&crc_data) != stored_crc {
            return Err(PngError::InvalidPng("チャンク CRC 不一致"));
        }
        pos = data_end + 4;

        match &kind {
            b"IHDR" => {
                if ihdr.is_some() || seen_idat {
                    return Err(PngError::InvalidPng("IHDR が重複している"));
                }
                if length != 13 {
                    return Err(PngError::InvalidPng("IHDR の長さが不正"));
                }
                let header = Ihdr {
                    width: u32::from_be_bytes([data[0], data[1], data[2], data[3]]),
                    height: u32::from_be_bytes([data[4], data[5], data[6], data[7]]),
                    bit_depth: data[8],
                    color_type: data[9],
                    interlace: data[12],
                };
                if data[10] != 0 {
                    return Err(PngError::Unsupported("PNG 圧縮方式が 0 でない"));
                }
                if data[11] != 0 {
                    return Err(PngError::Unsupported("PNG フィルタ方式が 0 でない"));
                }
                if header.interlace > 1 {
                    return Err(PngError::Unsupported("Adam7 以外のインターレース"));
                }
                let depth_ok = match header.color_type {
                    0 => matches!(header.bit_depth, 1 | 2 | 4 | 8 | 16),
                    2 | 4 | 6 => matches!(header.bit_depth, 8 | 16),
                    3 => matches!(header.bit_depth, 1 | 2 | 4 | 8),
                    _ => return Err(PngError::Unsupported("未知の PNG カラータイプ")),
                };
                if !depth_ok {
                    return Err(PngError::InvalidPng("カラータイプとビット深度の組み合わせが不正"));
                }
                check_dimensions(header.width, header.height)?;
                ihdr = Some(header);
            }
            b"PLTE" => {
                let header = ihdr.as_ref().ok_or(PngError::InvalidPng("IHDR より前に PLTE"))?;
                if palette.is_some() || seen_idat {
                    return Err(PngError::InvalidPng("PLTE の位置が不正"));
                }
                if length == 0 || length % 3 != 0 || length / 3 > 256 {
                    return Err(PngError::InvalidPng("PLTE の長さが不正"));
                }
                if header.color_type == 3 && length / 3 > (1usize << header.bit_depth) {
                    return Err(PngError::InvalidPng("PLTE がビット深度に対して多すぎる"));
                }
                palette = Some(data.to_vec());
            }
            b"tRNS" => {
                let header = ihdr.as_ref().ok_or(PngError::InvalidPng("IHDR より前に tRNS"))?;
                if trns.is_some() || seen_idat {
                    return Err(PngError::InvalidPng("tRNS の位置が不正"));
                }
                trns = Some(match header.color_type {
                    3 => {
                        let entries = palette
                            .as_ref()
                            .map(|p| p.len() / 3)
                            .ok_or(PngError::InvalidPng("PLTE より前に tRNS"))?;
                        if length > entries {
                            return Err(PngError::InvalidPng("tRNS が PLTE より長い"));
                        }
                        Trns::Palette(data.to_vec())
                    }
                    0 => {
                        if length != 2 {
                            return Err(PngError::InvalidPng("tRNS の長さが不正"));
                        }
                        Trns::Gray(u16::from_be_bytes([data[0], data[1]]))
                    }
                    2 => {
                        if length != 6 {
                            return Err(PngError::InvalidPng("tRNS の長さが不正"));
                        }
                        Trns::Rgb(
                            u16::from_be_bytes([data[0], data[1]]),
                            u16::from_be_bytes([data[2], data[3]]),
                            u16::from_be_bytes([data[4], data[5]]),
                        )
                    }
                    _ => return Err(PngError::InvalidPng("α 付きカラータイプに tRNS がある")),
                });
            }
            b"IDAT" => {
                let header = ihdr.as_ref().ok_or(PngError::InvalidPng("IHDR より前に IDAT"))?;
                if header.color_type == 3 && palette.is_none() {
                    return Err(PngError::InvalidPng("パレット画像に PLTE が無い"));
                }
                seen_idat = true;
                if idat.len() + length > MAX_PNG_BYTES {
                    return Err(PngError::TooLarge);
                }
                idat.extend_from_slice(data);
            }
            b"IEND" => {
                if length != 0 {
                    return Err(PngError::InvalidPng("IEND の長さが不正"));
                }
                seen_iend = true;
                break;
            }
            _ => {
                if ihdr.is_none() {
                    return Err(PngError::InvalidPng("先頭チャンクが IHDR でない"));
                }
                // 大文字始まりは critical チャンク。未知のものは読めない
                if kind[0].is_ascii_uppercase() {
                    return Err(PngError::Unsupported("未知の critical チャンク"));
                }
                // ancillary チャンク (gAMA 等) は無視する
            }
        }
    }
    if pos != png.len() {
        return Err(PngError::InvalidPng("IEND の後に余分なデータがある"));
    }
    if !seen_iend {
        return Err(PngError::InvalidPng("IEND が無い"));
    }
    let header = ihdr.ok_or(PngError::InvalidPng("IHDR が無い"))?;
    if !seen_idat || idat.is_empty() {
        return Err(PngError::InvalidPng("IDAT が無い"));
    }

    // 展開後サイズを先に確定し、inflate の上限として渡す (展開爆弾対策)
    let passes = pass_dimensions(&header);
    let mut raw_len: usize = 0;
    for &(pass_width, pass_height) in &passes {
        if pass_width == 0 || pass_height == 0 {
            continue;
        }
        let row_bytes = (pass_width as usize * header.bits_per_pixel() + 7) / 8;
        raw_len = raw_len
            .checked_add((row_bytes + 1) * pass_height as usize)
            .ok_or(PngError::TooLarge)?;
    }
    if raw_len > MAX_DECOMPRESSED_BYTES {
        return Err(PngError::TooLarge);
    }
    let raw = zlib_decompress(&idat, raw_len)?;

    let width = header.width as usize;
    let height = header.height as usize;
    let mut pixels = vec![0u8; width * height * 4];
    let filter_bpp = (header.bits_per_pixel() + 7) / 8;
    let mut offset = 0usize;
    for (pass_index, &(pass_width, pass_height)) in passes.iter().enumerate() {
        if pass_width == 0 || pass_height == 0 {
            continue;
        }
        let (x_start, y_start, x_step, y_step) = if header.interlace == 1 {
            ADAM7[pass_index]
        } else {
            (0, 0, 1, 1)
        };
        let row_bytes = (pass_width as usize * header.bits_per_pixel() + 7) / 8;
        let mut prev_row: Vec<u8> = Vec::new();
        let mut row = vec![0u8; row_bytes];
        for pass_y in 0..pass_height as usize {
            let filter = raw[offset];
            // swap 後は row が前々行のバッファ (初回は空) になるため長さを戻す
            row.resize(row_bytes, 0);
            row.copy_from_slice(&raw[offset + 1..offset + 1 + row_bytes]);
            offset += 1 + row_bytes;
            unfilter_row(filter, &mut row, &prev_row, filter_bpp)?;
            let y = y_start + pass_y * y_step;
            // 8bit の単純な形式 (canvas / 自前エンコーダの出力) は
            // サンプル単位の汎用経路を通さず直接展開する
            let fast_8bit = header.bit_depth == 8
                && (matches!(header.color_type, 4 | 6) || trns.is_none());
            match (fast_8bit, header.color_type) {
                (true, 6) => {
                    for pass_x in 0..pass_width as usize {
                        let out = (y * width + x_start + pass_x * x_step) * 4;
                        pixels[out..out + 4].copy_from_slice(&row[pass_x * 4..pass_x * 4 + 4]);
                    }
                }
                (true, 2) => {
                    for pass_x in 0..pass_width as usize {
                        let out = (y * width + x_start + pass_x * x_step) * 4;
                        pixels[out..out + 3].copy_from_slice(&row[pass_x * 3..pass_x * 3 + 3]);
                        pixels[out + 3] = 0xFF;
                    }
                }
                (true, 0) => {
                    for pass_x in 0..pass_width as usize {
                        let out = (y * width + x_start + pass_x * x_step) * 4;
                        let gray = row[pass_x];
                        pixels[out..out + 4].copy_from_slice(&[gray, gray, gray, 0xFF]);
                    }
                }
                (true, 4) => {
                    for pass_x in 0..pass_width as usize {
                        let out = (y * width + x_start + pass_x * x_step) * 4;
                        let gray = row[pass_x * 2];
                        pixels[out..out + 4]
                            .copy_from_slice(&[gray, gray, gray, row[pass_x * 2 + 1]]);
                    }
                }
                _ => {
                    for pass_x in 0..pass_width as usize {
                        let x = x_start + pass_x * x_step;
                        let rgba = extract_pixel(
                            &row,
                            pass_x,
                            &header,
                            palette.as_deref(),
                            trns.as_ref(),
                        )?;
                        let out = (y * width + x) * 4;
                        pixels[out..out + 4].copy_from_slice(&rgba);
                    }
                }
            }
            std::mem::swap(&mut prev_row, &mut row);
        }
    }
    Ok(RgbaImage {
        width: header.width,
        height: header.height,
        pixels,
    })
}

/// Adam7 の各パス (x開始, y開始, x間隔, y間隔)
const ADAM7: [(usize, usize, usize, usize); 7] = [
    (0, 0, 8, 8),
    (4, 0, 8, 8),
    (0, 4, 4, 8),
    (2, 0, 4, 4),
    (0, 2, 2, 4),
    (1, 0, 2, 2),
    (0, 1, 1, 2),
];

fn pass_dimensions(header: &Ihdr) -> Vec<(u32, u32)> {
    if header.interlace == 0 {
        return vec![(header.width, header.height)];
    }
    ADAM7
        .iter()
        .map(|&(x_start, y_start, x_step, y_step)| {
            let pass_width = if (header.width as usize) <= x_start {
                0
            } else {
                (header.width as usize - x_start).div_ceil(x_step)
            };
            let pass_height = if (header.height as usize) <= y_start {
                0
            } else {
                (header.height as usize - y_start).div_ceil(y_step)
            };
            (pass_width as u32, pass_height as u32)
        })
        .collect()
}

fn unfilter_row(filter: u8, row: &mut [u8], prev: &[u8], bpp: usize) -> Result<()> {
    if filter > 4 {
        return Err(PngError::InvalidPng("行フィルタ種別が不正"));
    }
    for i in 0..row.len() {
        let a = if i >= bpp { row[i - bpp] } else { 0 };
        let b = prev.get(i).copied().unwrap_or(0);
        let c = if i >= bpp {
            prev.get(i - bpp).copied().unwrap_or(0)
        } else {
            0
        };
        let predictor = match filter {
            0 => 0,
            1 => a,
            2 => b,
            3 => ((a as u16 + b as u16) / 2) as u8,
            _ => paeth(a as i32, b as i32, c as i32),
        };
        row[i] = row[i].wrapping_add(predictor);
    }
    Ok(())
}

/// 行内のビット位置からサンプル 1 つを取り出す (生の値のまま)。
fn sample(row: &[u8], bit_offset: usize, bit_depth: u8) -> Option<u32> {
    match bit_depth {
        16 => {
            let i = bit_offset / 8;
            Some(u16::from_be_bytes([*row.get(i)?, *row.get(i + 1)?]) as u32)
        }
        8 => row.get(bit_offset / 8).map(|&b| b as u32),
        depth => {
            let byte = *row.get(bit_offset / 8)?;
            let shift = 8 - depth - (bit_offset % 8) as u8;
            let mask = (1u16 << depth) - 1;
            Some(((byte >> shift) as u16 & mask) as u32)
        }
    }
}

/// サンプルを 8bit へ。16bit は上位バイト、1/2/4bit は全域へ引き伸ばす。
fn sample_to_8(value: u32, bit_depth: u8) -> u8 {
    match bit_depth {
        16 => (value >> 8) as u8,
        8 => value as u8,
        depth => {
            let max = (1u32 << depth) - 1;
            (value * 255 / max) as u8
        }
    }
}

fn extract_pixel(
    row: &[u8],
    x: usize,
    header: &Ihdr,
    palette: Option<&[u8]>,
    trns: Option<&Trns>,
) -> Result<[u8; 4]> {
    let depth = header.bit_depth;
    let base = x * header.bits_per_pixel();
    let get = |channel: usize| -> Result<u32> {
        sample(row, base + channel * depth as usize, depth)
            .ok_or(PngError::InvalidPng("画素データが不足している"))
    };
    Ok(match header.color_type {
        0 => {
            let value = get(0)?;
            let gray = sample_to_8(value, depth);
            let alpha = match trns {
                Some(Trns::Gray(transparent)) if value == *transparent as u32 => 0,
                _ => 0xFF,
            };
            [gray, gray, gray, alpha]
        }
        2 => {
            let (r, g, b) = (get(0)?, get(1)?, get(2)?);
            let alpha = match trns {
                Some(Trns::Rgb(tr, tg, tb))
                    if r == *tr as u32 && g == *tg as u32 && b == *tb as u32 =>
                {
                    0
                }
                _ => 0xFF,
            };
            [
                sample_to_8(r, depth),
                sample_to_8(g, depth),
                sample_to_8(b, depth),
                alpha,
            ]
        }
        3 => {
            let index = get(0)? as usize;
            let palette = palette.ok_or(PngError::InvalidPng("PLTE が無い"))?;
            let entry = palette
                .get(index * 3..index * 3 + 3)
                .ok_or(PngError::InvalidPng("パレット添字が範囲外"))?;
            let alpha = match trns {
                Some(Trns::Palette(alphas)) => alphas.get(index).copied().unwrap_or(0xFF),
                _ => 0xFF,
            };
            [entry[0], entry[1], entry[2], alpha]
        }
        4 => {
            let gray = sample_to_8(get(0)?, depth);
            [gray, gray, gray, sample_to_8(get(1)?, depth)]
        }
        _ => [
            sample_to_8(get(0)?, depth),
            sample_to_8(get(1)?, depth),
            sample_to_8(get(2)?, depth),
            sample_to_8(get(3)?, depth),
        ],
    })
}

// ---------------------------------------------------------------------------
// CRC32 / Adler-32
// ---------------------------------------------------------------------------

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                0xEDB8_8320 ^ (crc >> 1)
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc = CRC_TABLE[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65_521;
    let (mut a, mut b) = (1u32, 0u32);
    // 5552 バイトごとに剰余を取る (u32 が溢れない最大の塊)
    for chunk in data.chunks(5_552) {
        for &byte in chunk {
            a += byte as u32;
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    (b << 16) | a
}

// ---------------------------------------------------------------------------
// zlib / deflate 圧縮 (LZ77 + 固定 Huffman、stored へフォールバック)
// ---------------------------------------------------------------------------

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u32; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u32; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn length_symbol(length: usize) -> (usize, u32, u32) {
    // 258 は 284 + 31 ではなく 285 (追加ビット無し) で表す
    if length == 258 {
        return (285, 0, 0);
    }
    let mut symbol = 0;
    while symbol + 1 < 29 && (LENGTH_BASE[symbol + 1] as usize) <= length {
        symbol += 1;
    }
    (
        257 + symbol,
        length as u32 - LENGTH_BASE[symbol] as u32,
        LENGTH_EXTRA[symbol],
    )
}

fn dist_symbol(dist: usize) -> (usize, u32, u32) {
    let mut symbol = 0;
    while symbol + 1 < 30 && (DIST_BASE[symbol + 1] as usize) <= dist {
        symbol += 1;
    }
    (
        symbol,
        dist as u32 - DIST_BASE[symbol] as u32,
        DIST_EXTRA[symbol],
    )
}

/// コード長から正準 Huffman コードを割り当てる (妥当性は呼び出し側で検証)。
fn canonical_codes(lengths: &[u8]) -> Vec<u16> {
    let mut count = [0u32; 16];
    for &len in lengths {
        count[len as usize] += 1;
    }
    count[0] = 0;
    let mut next_code = [0u32; 16];
    let mut code = 0u32;
    for bits in 1..16 {
        code = (code + count[bits - 1]) << 1;
        next_code[bits] = code;
    }
    lengths
        .iter()
        .map(|&len| {
            if len == 0 {
                0
            } else {
                let assigned = next_code[len as usize];
                next_code[len as usize] += 1;
                assigned as u16
            }
        })
        .collect()
}

fn fixed_literal_lengths() -> [u8; 288] {
    let mut lengths = [0u8; 288];
    lengths[0..144].fill(8);
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    lengths[280..288].fill(8);
    lengths
}

struct BitWriter {
    out: Vec<u8>,
    acc: u32,
    bits: u32,
}

impl BitWriter {
    fn new(capacity: usize) -> Self {
        BitWriter {
            out: Vec::with_capacity(capacity),
            acc: 0,
            bits: 0,
        }
    }

    /// 下位ビットから詰める (deflate の通常フィールド)。
    fn push_bits(&mut self, value: u32, count: u32) {
        self.acc |= value << self.bits;
        self.bits += count;
        while self.bits >= 8 {
            self.out.push(self.acc as u8);
            self.acc >>= 8;
            self.bits -= 8;
        }
    }

    /// Huffman コードは上位ビットから書く。
    fn push_code(&mut self, code: u16, count: u32) {
        let reversed = (code as u32).reverse_bits() >> (32 - count);
        self.push_bits(reversed, count);
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.out.push(self.acc as u8);
        }
        self.out
    }
}

/// ハッシュチェーンによる LZ77 一致検索。
/// 前方参照表は窓サイズ (32768) のリングにし、入力が大きくても
/// メモリが入力長に比例しないようにする (古いリンクが上書きされたら
/// チェーンを打ち切るだけで、正しさには影響しない)。
struct MatchFinder<'a> {
    data: &'a [u8],
    head: Vec<i32>,
    prev: Vec<i32>,
}

const WINDOW_SIZE: usize = 32_768;
const MAX_MATCH: usize = 258;
/// チェーン探索の上限。大きくすると圧縮率は僅かに上がるが、写真風データで
/// 極端に遅くなる (128 では 1080p 写真風で約 4 秒)。32 で実測、圧縮率の
/// 劣化は 1% 未満で速度は数倍になる。
const MAX_CHAIN: usize = 32;

impl<'a> MatchFinder<'a> {
    fn new(data: &'a [u8]) -> Self {
        MatchFinder {
            data,
            head: vec![-1; WINDOW_SIZE],
            prev: vec![-1; WINDOW_SIZE],
        }
    }

    fn hash(&self, pos: usize) -> usize {
        let value = self.data[pos] as u32
            | (self.data[pos + 1] as u32) << 8
            | (self.data[pos + 2] as u32) << 16;
        (value.wrapping_mul(0x9E37_79B1) >> 17) as usize & (WINDOW_SIZE - 1)
    }

    fn insert(&mut self, pos: usize) {
        if pos + 3 > self.data.len() {
            return;
        }
        let hash = self.hash(pos);
        self.prev[pos & (WINDOW_SIZE - 1)] = self.head[hash];
        self.head[hash] = pos as i32;
    }

    /// `pos` から始まる最長一致 (長さ, 距離)。3 バイト未満なら None。
    fn find(&self, pos: usize) -> Option<(usize, usize)> {
        let max_len = MAX_MATCH.min(self.data.len() - pos);
        if max_len < 3 {
            return None;
        }
        let mut candidate = self.head[self.hash(pos)];
        let mut best_len = 2usize;
        let mut best_dist = 0usize;
        let mut chain = 0usize;
        while candidate >= 0 {
            let cand = candidate as usize;
            if cand >= pos || pos - cand > WINDOW_SIZE {
                break;
            }
            // 既存の最長を伸ばせない候補は先に弾く
            let promising = best_len < 3
                || best_len >= max_len
                || self.data[cand + best_len] == self.data[pos + best_len];
            if promising {
                let len = match_length(self.data, cand, pos, max_len);
                if len > best_len {
                    best_len = len;
                    best_dist = pos - cand;
                    if len >= max_len || len >= 64 {
                        break;
                    }
                }
            }
            let next = self.prev[cand & (WINDOW_SIZE - 1)];
            if next >= candidate {
                break; // リング上書きで古いリンクが壊れている
            }
            candidate = next;
            chain += 1;
            if chain >= MAX_CHAIN {
                break;
            }
        }
        if best_len >= 3 {
            Some((best_len, best_dist))
        } else {
            None
        }
    }
}

fn match_length(data: &[u8], cand: usize, pos: usize, max_len: usize) -> usize {
    let mut len = 0usize;
    while len + 8 <= max_len {
        let a = u64::from_le_bytes(data[cand + len..cand + len + 8].try_into().unwrap());
        let b = u64::from_le_bytes(data[pos + len..pos + len + 8].try_into().unwrap());
        let diff = a ^ b;
        if diff != 0 {
            return len + (diff.trailing_zeros() / 8) as usize;
        }
        len += 8;
    }
    while len < max_len && data[cand + len] == data[pos + len] {
        len += 1;
    }
    len
}

/// deflate 固定 Huffman ブロック 1 つ分のバイト列 (zlib ヘッダ無し)。
fn deflate_fixed(data: &[u8]) -> Vec<u8> {
    let lit_lengths = fixed_literal_lengths();
    let lit_codes = canonical_codes(&lit_lengths);
    let dist_lengths = [5u8; 30];
    let dist_codes = canonical_codes(&dist_lengths);
    let mut writer = BitWriter::new(data.len() / 2 + 16);
    writer.push_bits(1, 1); // BFINAL
    writer.push_bits(0b01, 2); // BTYPE = 固定 Huffman

    let mut finder = MatchFinder::new(data);
    let mut pos = 0usize;
    while pos < data.len() {
        match finder.find(pos) {
            Some((length, dist)) => {
                // 1 バイト先の方が長い一致ならリテラルを 1 つ出してずらす
                // (簡易 lazy matching)。pos はここで挿入済みになる。
                let mut inserted_pos = false;
                if length <= 32 && pos + 1 < data.len() {
                    finder.insert(pos);
                    inserted_pos = true;
                    if let Some((next_len, _)) = finder.find(pos + 1) {
                        if next_len > length {
                            let byte = data[pos] as usize;
                            writer.push_code(lit_codes[byte], lit_lengths[byte] as u32);
                            pos += 1;
                            continue;
                        }
                    }
                }
                let (symbol, extra_value, extra_bits) = length_symbol(length);
                writer.push_code(lit_codes[symbol], lit_lengths[symbol] as u32);
                if extra_bits > 0 {
                    writer.push_bits(extra_value, extra_bits);
                }
                let (dist_sym, dist_extra_value, dist_extra_bits) = dist_symbol(dist);
                writer.push_code(dist_codes[dist_sym], 5);
                if dist_extra_bits > 0 {
                    writer.push_bits(dist_extra_value, dist_extra_bits);
                }
                let insert_from = if inserted_pos { pos + 1 } else { pos };
                for p in insert_from..pos + length - 1 {
                    finder.insert(p);
                }
                pos += length;
            }
            None => {
                let byte = data[pos] as usize;
                writer.push_code(lit_codes[byte], lit_lengths[byte] as u32);
                finder.insert(pos);
                pos += 1;
            }
        }
    }
    writer.push_code(lit_codes[256], lit_lengths[256] as u32); // 終端
    writer.finish()
}

/// zlib ストリームへ圧縮する。固定 Huffman の方が stored より大きい
/// (写真のような圧縮しにくいデータ) 場合は stored blocks を使う。
fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let fixed = deflate_fixed(data);
    let stored_len = data.len() + 5 * data.len().div_ceil(65_535).max(1);
    let mut out = Vec::with_capacity(fixed.len().min(stored_len) + 6);
    if fixed.len() <= stored_len {
        out.extend_from_slice(&[0x78, 0x9C]); // 32K 窓、FLEVEL=2
        out.extend_from_slice(&fixed);
    } else {
        out.extend_from_slice(&[0x78, 0x01]); // 32K 窓、FLEVEL=0
        if data.is_empty() {
            out.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
        } else {
            let chunks: Vec<&[u8]> = data.chunks(65_535).collect();
            for (i, chunk) in chunks.iter().enumerate() {
                out.push(if i + 1 == chunks.len() { 0x01 } else { 0x00 });
                out.extend_from_slice(&(chunk.len() as u16).to_le_bytes());
                out.extend_from_slice(&(!(chunk.len() as u16)).to_le_bytes());
                out.extend_from_slice(chunk);
            }
        }
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

// ---------------------------------------------------------------------------
// zlib / deflate 展開 (inflate)
// ---------------------------------------------------------------------------

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_cnt: u32,
    bits_consumed: u64,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        BitReader {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_cnt: 0,
            bits_consumed: 0,
        }
    }

    fn refill(&mut self) {
        while self.bit_cnt <= 56 && self.byte_pos < self.data.len() {
            self.bit_buf |= (self.data[self.byte_pos] as u64) << self.bit_cnt;
            self.byte_pos += 1;
            self.bit_cnt += 8;
        }
    }

    /// 次の `count` ビットを消費せずに見る。入力が尽きた分は 0 で埋まるが、
    /// 実際に消費する時点で [`BitReader::drop_bits`] が範囲外を弾く。
    fn peek(&mut self, count: u32) -> usize {
        self.refill();
        (self.bit_buf & ((1u64 << count) - 1)) as usize
    }

    fn drop_bits(&mut self, count: u32) -> Result<()> {
        if self.bits_consumed + count as u64 > (self.data.len() as u64) * 8 {
            return Err(PngError::InvalidPng("deflate ストリームが切り捨てられている"));
        }
        self.refill();
        self.bit_buf >>= count;
        self.bit_cnt = self.bit_cnt.saturating_sub(count);
        self.bits_consumed += count as u64;
        Ok(())
    }

    fn read(&mut self, count: u32) -> Result<u32> {
        if count == 0 {
            return Ok(0);
        }
        let value = self.peek(count) as u32;
        self.drop_bits(count)?;
        Ok(value)
    }

    fn align_to_byte(&mut self) -> Result<()> {
        let padding = (8 - (self.bits_consumed % 8) as u32) % 8;
        self.drop_bits(padding)
    }
}

/// 正準 Huffman 復号表。最大コード長ぶんの全ビット列で引けるようにし、
/// 1 シンボル = 表引き 1 回で済ませる。未割り当てのビット列は長さ 0。
struct Huffman {
    table: Vec<(u16, u8)>,
    max_len: u8,
}

impl Huffman {
    fn build(lengths: &[u8]) -> Result<Huffman> {
        if lengths.iter().all(|&len| len == 0) {
            // 空の表。実際に引かれたらエラーになる
            // (距離コードが全く使われないストリームはこれで通る)
            return Ok(Huffman {
                table: vec![(0, 0)],
                max_len: 0,
            });
        }
        if lengths.iter().any(|&len| len > 15) {
            return Err(PngError::InvalidPng("Huffman コード長が不正"));
        }
        // Kraft の不等式で過剰・不足を判定する
        let mut count = [0i32; 16];
        for &len in lengths {
            count[len as usize] += 1;
        }
        let mut left = 1i32;
        for bits in 1..16 {
            left <<= 1;
            left -= count[bits];
            if left < 0 {
                return Err(PngError::InvalidPng("Huffman コードが過剰に割り当てられている"));
            }
        }
        let nonzero = lengths.iter().filter(|&&len| len != 0).count();
        if left > 0 && nonzero != 1 {
            // 不完全なコードは、シンボル 1 つだけの場合 (距離コードで
            // よくある) を除いて不正
            return Err(PngError::InvalidPng("Huffman コードが不完全"));
        }
        let max_len = *lengths.iter().max().unwrap();
        let codes = canonical_codes(lengths);
        let table_size = 1usize << max_len;
        let mut table = vec![(0u16, 0u8); table_size];
        for (symbol, &len) in lengths.iter().enumerate() {
            if len == 0 {
                continue;
            }
            // 表の添字はビット列を下位から読んだ形なので、コードを反転して置く。
            // コードより長い分は全パターンに複製する。
            let reversed = ((codes[symbol] as u32).reverse_bits() >> (32 - len as u32)) as usize;
            let step = 1usize << len;
            let mut index = reversed;
            while index < table_size {
                table[index] = (symbol as u16, len);
                index += step;
            }
        }
        Ok(Huffman { table, max_len })
    }

    fn decode(&self, reader: &mut BitReader) -> Result<u16> {
        if self.max_len == 0 {
            return Err(PngError::InvalidPng("Huffman コードが定義されていない"));
        }
        let (symbol, len) = self.table[reader.peek(self.max_len as u32)];
        if len == 0 {
            return Err(PngError::InvalidPng("不正な Huffman コード"));
        }
        reader.drop_bits(len as u32)?;
        Ok(symbol)
    }
}

fn inflate_block(
    reader: &mut BitReader,
    out: &mut Vec<u8>,
    expected_len: usize,
    lit: &Huffman,
    dist: &Huffman,
) -> Result<()> {
    loop {
        let symbol = lit.decode(reader)?;
        match symbol {
            0..=255 => {
                if out.len() >= expected_len {
                    return Err(PngError::InvalidPng("展開後サイズが想定を超えている"));
                }
                out.push(symbol as u8);
            }
            256 => return Ok(()),
            257..=285 => {
                let index = (symbol - 257) as usize;
                let length = LENGTH_BASE[index] as usize
                    + reader.read(LENGTH_EXTRA[index])? as usize;
                let dist_symbol = dist.decode(reader)?;
                if dist_symbol > 29 {
                    return Err(PngError::InvalidPng("距離シンボルが不正"));
                }
                let distance = DIST_BASE[dist_symbol as usize] as usize
                    + reader.read(DIST_EXTRA[dist_symbol as usize])? as usize;
                if distance > out.len() {
                    return Err(PngError::InvalidPng("距離が展開済み範囲を超えている"));
                }
                if out.len() + length > expected_len {
                    return Err(PngError::InvalidPng("展開後サイズが想定を超えている"));
                }
                // 重ならない場合は一括コピー、重なる場合はパターンを繰り返す
                let mut remaining = length;
                while remaining > 0 {
                    let start = out.len() - distance;
                    let take = remaining.min(distance);
                    out.extend_from_within(start..start + take);
                    remaining -= take;
                }
            }
            _ => return Err(PngError::InvalidPng("リテラル/長さシンボルが不正")),
        }
    }
}

const CODE_LENGTH_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

fn read_dynamic_tables(reader: &mut BitReader) -> Result<(Huffman, Huffman)> {
    let lit_count = reader.read(5)? as usize + 257;
    let dist_count = reader.read(5)? as usize + 1;
    let code_len_count = reader.read(4)? as usize + 4;
    let mut code_lengths = [0u8; 19];
    for &index in CODE_LENGTH_ORDER.iter().take(code_len_count) {
        code_lengths[index] = reader.read(3)? as u8;
    }
    let code_huffman = Huffman::build(&code_lengths)?;
    let total = lit_count + dist_count;
    let mut lengths = vec![0u8; total];
    let mut i = 0usize;
    while i < total {
        let symbol = code_huffman.decode(reader)?;
        match symbol {
            0..=15 => {
                lengths[i] = symbol as u8;
                i += 1;
            }
            16 => {
                if i == 0 {
                    return Err(PngError::InvalidPng("繰り返しの対象が無い"));
                }
                let repeat = 3 + reader.read(2)? as usize;
                if i + repeat > total {
                    return Err(PngError::InvalidPng("コード長が多すぎる"));
                }
                let previous = lengths[i - 1];
                for _ in 0..repeat {
                    lengths[i] = previous;
                    i += 1;
                }
            }
            17 => {
                let repeat = 3 + reader.read(3)? as usize;
                if i + repeat > total {
                    return Err(PngError::InvalidPng("コード長が多すぎる"));
                }
                i += repeat; // 0 のまま
            }
            18 => {
                let repeat = 11 + reader.read(7)? as usize;
                if i + repeat > total {
                    return Err(PngError::InvalidPng("コード長が多すぎる"));
                }
                i += repeat;
            }
            _ => return Err(PngError::InvalidPng("コード長シンボルが不正")),
        }
    }
    if lengths[256] == 0 {
        return Err(PngError::InvalidPng("終端シンボルのコードが無い"));
    }
    let lit = Huffman::build(&lengths[..lit_count])?;
    let dist = Huffman::build(&lengths[lit_count..])?;
    Ok((lit, dist))
}

/// deflate ストリームを展開する。出力はちょうど `expected_len` バイトで
/// なければならない (PNG では展開後サイズが寸法から確定するため)。
fn inflate(data: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    if expected_len > MAX_DECOMPRESSED_BYTES {
        return Err(PngError::TooLarge);
    }
    let mut reader = BitReader::new(data);
    let mut out = Vec::with_capacity(expected_len.min(8 * 1024 * 1024));
    let mut fixed_tables: Option<(Huffman, Huffman)> = None;
    loop {
        let is_final = reader.read(1)? == 1;
        let block_type = reader.read(2)?;
        match block_type {
            0 => {
                reader.align_to_byte()?;
                let length = reader.read(16)? as usize;
                let complement = reader.read(16)? as usize;
                if length ^ complement != 0xFFFF {
                    return Err(PngError::InvalidPng("stored ブロックの長さが不正"));
                }
                if out.len() + length > expected_len {
                    return Err(PngError::InvalidPng("展開後サイズが想定を超えている"));
                }
                for _ in 0..length {
                    out.push(reader.read(8)? as u8);
                }
            }
            1 => {
                if fixed_tables.is_none() {
                    // 距離コードは 5bit × 32 個のうち 30, 31 が未使用。
                    // 表としては完全なコードとして作り、使用時に弾く。
                    fixed_tables = Some((
                        Huffman::build(&fixed_literal_lengths())?,
                        Huffman::build(&[5u8; 32])?,
                    ));
                }
                let (lit, dist) = fixed_tables.as_ref().unwrap();
                inflate_block(&mut reader, &mut out, expected_len, lit, dist)?;
            }
            2 => {
                let (lit, dist) = read_dynamic_tables(&mut reader)?;
                inflate_block(&mut reader, &mut out, expected_len, &lit, &dist)?;
            }
            _ => return Err(PngError::InvalidPng("deflate ブロック種別が不正")),
        }
        if is_final {
            break;
        }
    }
    if (reader.bits_consumed as usize).div_ceil(8) != data.len() {
        return Err(PngError::InvalidPng("deflate ストリームの後に余分なデータがある"));
    }
    if out.len() != expected_len {
        return Err(PngError::InvalidPng("展開後サイズが想定と一致しない"));
    }
    Ok(out)
}

/// zlib ストリーム (ヘッダ + deflate + Adler-32) を展開する。
fn zlib_decompress(data: &[u8], expected_len: usize) -> Result<Vec<u8>> {
    if data.len() < 6 {
        return Err(PngError::InvalidPng("zlib ストリームが短すぎる"));
    }
    let (cmf, flg) = (data[0] as u32, data[1] as u32);
    if (cmf * 256 + flg) % 31 != 0 || cmf & 0x0F != 8 || cmf >> 4 > 7 {
        return Err(PngError::InvalidPng("zlib ヘッダが不正"));
    }
    if flg & 0x20 != 0 {
        return Err(PngError::Unsupported("プリセット辞書付き zlib"));
    }
    let expected_adler = u32::from_be_bytes([
        data[data.len() - 4],
        data[data.len() - 3],
        data[data.len() - 2],
        data[data.len() - 1],
    ]);
    let out = inflate(&data[2..data.len() - 4], expected_len)?;
    if adler32(&out) != expected_adler {
        return Err(PngError::InvalidPng("Adler-32 不一致"));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// テスト
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // フィクスチャは Python (Pillow 10.2 / zlib) で生成した実物。
    // 生成条件は各定数名とテスト側の期待値生成式を参照。
    const PNG_INTERLACED_RGBA: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,13,0,0,0,11,8,6,0,0,1,211,181,55,247,0,0,1,232,73,68,65,84,120,218,13,207,33,171,180,64,20,198,241,211,110,187,69,150,41,219,4,131,97,192,166,201,164,73,155,205,1,193,102,19,13,219,182,77,25,182,221,34,111,155,236,23,152,228,87,24,204,11,130,48,140,32,8,130,32,8,130,175,241,240,227,255,192,1,0,184,26,112,39,0,225,94,141,40,39,136,224,185,41,72,190,16,137,100,83,226,243,5,32,207,43,34,238,214,144,100,82,164,252,130,5,191,71,5,246,210,65,56,130,69,236,163,34,225,210,145,252,62,68,120,84,34,95,58,241,30,1,240,239,101,225,231,17,97,123,171,176,187,52,56,156,58,156,140,10,231,247,40,179,47,139,185,71,196,194,173,98,201,210,176,124,234,88,57,42,246,190,81,135,151,165,147,35,210,249,86,233,114,105,244,123,234,244,103,84,250,223,23,12,248,57,61,120,236,25,152,43,5,103,110,193,87,61,196,3,24,248,113,122,216,220,51,236,172,20,251,115,139,99,213,227,244,6,98,158,30,113,246,140,248,43,37,241,220,146,84,245,164,184,129,57,167,199,252,61,99,241,74,89,58,183,172,80,61,123,221,32,252,211,19,241,158,137,116,165,162,152,91,241,82,189,160,55,232,248,244,116,186,103,186,88,169,126,205,173,166,170,215,127,3,0,250,185,12,244,123,90,232,113,120,232,185,71,200,220,50,100,175,21,114,22,138,220,185,65,254,212,162,80,117,40,30,123,148,12,10,165,247,159,193,227,50,130,231,105,5,230,225,5,246,30,5,206,150,5,238,90,5,254,66,131,112,110,130,120,106,131,68,117,65,58,246,65,62,168,160,184,163,218,188,140,218,62,173,218,57,188,218,221,163,218,223,178,58,92,171,58,94,104,157,204,77,157,78,109,157,171,174,46,198,190,46,7,85,191,238,136,59,151,193,221,211,226,254,225,241,112,143,120,188,101,60,89,43,158,46,148,231,115,195,139,169,229,165,234,248,107,236,249,123,80,156,222,145,244,47,67,134,167,37,227,195,147,201,30,201,116,203,100,190,86,178,88,168,44,231,70,190,166,86,190,85,39,233,216,203,207,160,228,223,247,63,23,158,47,97,217,210,41,90,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_PALETTE_TRNS: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,3,0,0,0,2,8,3,0,0,0,170,170,150,40,0,0,3,0,80,76,84,69,255,0,0,0,255,0,0,0,255,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,20,207,139,67,0,0,0,3,116,82,78,83,128,255,0,136,103,34,44,0,0,0,16,73,68,65,84,120,156,99,96,96,100,98,96,98,100,0,0,0,32,0,7,29,43,112,160,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_PALETTE_TRNS_EXPECTED: &[u8] = &[255,0,0,128,0,255,0,255,0,0,255,0,0,0,255,0,0,255,0,255,255,0,0,128];
    const PNG_GRAY1: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,10,0,0,0,2,1,0,0,0,0,73,26,112,125,0,0,0,14,73,68,65,84,120,156,99,140,124,206,120,230,11,0,7,244,3,3,142,178,56,239,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_GRAY1_EXPECTED: &[u8] = &[0,0,0,255,255,255,255,255,0,0,0,255,255,255,255,255,255,255,255,255,0,0,0,255,0,0,0,255,255,255,255,255,0,0,0,255,255,255,255,255,255,255,255,255,255,255,255,255,0,0,0,255,0,0,0,255,255,255,255,255,255,255,255,255,0,0,0,255,0,0,0,255,255,255,255,255,255,255,255,255];
    const PNG_GRAY16: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,3,0,0,0,1,16,0,0,0,0,110,27,151,43,0,0,0,15,73,68,65,84,120,156,99,96,96,104,104,248,255,31,0,6,132,2,255,70,96,222,182,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_LA: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,2,0,0,0,2,8,4,0,0,0,216,191,197,175,0,0,0,18,73,68,65,84,120,156,99,228,250,31,213,200,112,130,225,191,3,0,19,64,3,237,44,169,54,23,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_LA_EXPECTED: &[u8] = &[10,10,10,255,100,100,100,128,200,200,200,0,255,255,255,64];
    const PNG_RGB_TRNS: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,3,0,0,0,1,8,2,0,0,0,148,130,131,227,0,0,0,6,116,82,78,83,0,255,0,0,0,0,164,194,192,29,0,0,0,18,73,68,65,84,120,156,99,248,207,192,192,240,159,225,63,3,3,0,16,249,2,254,152,19,109,10,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_RGB_TRNS_EXPECTED: &[u8] = &[255,0,0,0,0,255,0,255,255,0,0,0];
    const PNG_RGB_GRADIENT: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,64,0,0,0,48,8,2,0,0,0,46,41,235,72,0,0,0,171,73,68,65,84,120,218,237,153,91,10,128,32,16,69,111,88,110,172,165,182,164,150,209,2,250,10,250,144,36,164,4,163,135,19,7,6,25,134,65,24,244,122,184,216,72,106,229,44,71,231,164,69,242,70,215,48,128,151,102,201,73,246,242,120,2,86,215,120,2,97,172,105,75,226,148,181,215,19,13,216,203,209,64,101,26,216,199,120,84,76,238,226,247,253,25,14,216,168,163,1,56,0,7,208,64,181,28,56,139,161,164,57,243,174,223,179,255,5,63,80,87,63,26,128,3,112,0,13,224,7,240,3,104,0,14,192,1,52,96,202,15,148,70,255,228,230,111,252,15,56,254,7,224,0,28,128,3,248,1,252,0,126,0,14,192,1,56,240,83,13,172,30,78,8,158,22,128,4,6,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_GRAY2: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,4,0,0,0,1,2,0,0,0,0,150,231,72,176,0,0,0,10,73,68,65,84,120,218,99,144,6,0,0,29,0,28,35,124,143,172,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_GRAY4: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,3,0,0,0,1,4,0,0,0,0,251,123,166,105,0,0,0,11,73,68,65,84,120,218,99,224,248,0,0,1,3,0,249,175,207,237,78,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_PALETTE4: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,2,0,0,0,1,4,3,0,0,0,6,12,98,185,0,0,0,9,80,76,84,69,255,0,0,0,255,0,0,0,255,45,74,205,138,0,0,0,10,73,68,65,84,120,218,99,16,2,0,0,20,0,19,175,149,1,86,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_RGB16: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,1,0,0,0,1,16,2,0,0,0,192,231,143,157,0,0,0,15,73,68,65,84,120,218,99,16,50,105,104,248,207,0,0,6,245,2,70,169,44,240,141,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_RGBA16: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,1,0,0,0,1,16,6,0,0,0,79,133,24,202,0,0,0,17,73,68,65,84,120,218,99,248,255,159,129,161,161,193,193,1,0,19,58,3,127,45,115,134,55,0,0,0,0,73,69,78,68,174,66,96,130];
    const PNG_GRAY_TRNS: &[u8] = &[137,80,78,71,13,10,26,10,0,0,0,13,73,72,68,82,0,0,0,2,0,0,0,1,8,0,0,0,0,209,73,32,86,0,0,0,2,116,82,78,83,0,42,173,40,4,238,0,0,0,11,73,68,65,84,120,218,99,208,98,7,0,0,94,0,50,172,209,102,71,0,0,0,0,73,69,78,68,174,66,96,130];
    const ZLIB_STORED: &[u8] = &[120,1,1,32,3,223,252,0,7,14,21,28,35,42,49,56,63,70,77,84,92,99,106,113,120,127,134,141,148,155,162,169,176,184,191,198,205,212,219,226,233,240,247,3,10,17,25,32,39,46,53,60,67,74,81,88,95,102,109,117,124,131,138,145,152,159,166,173,180,187,194,201,209,216,223,230,237,244,0,7,14,21,28,35,42,50,57,64,71,78,85,92,99,106,113,120,127,134,142,149,156,163,170,177,184,191,198,205,212,219,226,234,241,248,4,11,18,25,32,39,46,53,60,67,75,82,89,96,103,110,117,124,131,138,145,152,159,167,174,181,188,195,202,209,216,223,230,237,244,0,8,15,22,29,36,43,50,57,64,71,78,85,92,100,107,114,121,128,135,142,149,156,163,170,177,184,192,199,206,213,220,227,234,241,248,4,11,18,25,33,40,47,54,61,68,75,82,89,96,103,110,117,125,132,139,146,153,160,167,174,181,188,195,202,209,217,224,231,238,245,1,8,15,22,29,36,43,50,58,65,72,79,86,93,100,107,114,121,128,135,142,150,157,164,171,178,185,192,199,206,213,220,227,234,242,249,5,12,19,26,33,40,47,54,61,68,75,83,90,97,104,111,118,125,132,139,146,153,160,167,175,182,189,196,203,210,217,224,231,238,245,1,8,16,23,30,37,44,51,58,65,72,79,86,93,100,108,115,122,129,136,143,150,157,164,171,178,185,192,200,207,214,221,228,235,242,249,5,12,19,26,33,41,48,55,62,69,76,83,90,97,104,111,118,125,133,140,147,154,161,168,175,182,189,196,203,210,217,225,232,239,246,2,9,16,23,30,37,44,51,58,66,73,80,87,94,101,108,115,122,129,136,143,150,158,165,172,179,186,193,200,207,214,221,228,235,242,250,6,13,20,27,34,41,48,55,62,69,76,83,91,98,105,112,119,126,133,140,147,154,161,168,175,183,190,197,204,211,218,225,232,239,246,2,9,16,24,31,38,45,52,59,66,73,80,87,94,101,108,116,123,130,137,144,151,158,165,172,179,186,193,200,208,215,222,229,236,243,250,6,13,20,27,34,41,49,56,63,70,77,84,91,98,105,112,119,126,133,141,148,155,162,169,176,183,190,197,204,211,218,225,233,240,247,3,10,17,24,31,38,45,52,59,66,74,81,88,95,102,109,116,123,130,137,144,151,158,166,173,180,187,194,201,208,215,222,229,236,243,250,7,14,21,28,35,42,49,56,63,70,77,84,91,99,106,113,120,127,134,141,148,155,162,169,176,183,191,198,205,212,219,226,233,240,247,3,10,17,24,32,39,46,53,60,67,74,81,88,95,102,109,116,124,131,138,145,152,159,166,173,180,187,194,201,208,216,223,230,237,244,0,7,14,21,28,35,42,49,57,64,71,78,85,92,99,106,113,120,127,134,141,149,156,163,170,177,184,191,198,205,212,219,226,233,241,248,4,11,18,25,32,39,46,53,60,67,74,82,89,96,103,110,117,124,131,138,145,152,159,166,174,181,188,195,202,209,216,223,230,237,244,0,7,15,22,29,36,43,50,57,64,71,78,85,92,99,107,114,121,128,135,142,149,156,163,170,177,184,191,199,206,213,220,227,234,241,248,4,11,18,25,32,40,47,54,61,68,75,82,89,96,103,110,117,124,132,139,146,153,160,167,174,181,188,195,202,209,216,224,231,238,245,1,8,15,22,29,36,43,50,57,65,72,79,86,93,100,107,114,121,128,135,142,149,157,164,171,178,185,192,199,206,213,220,227,234,241,249,5,12,19,26,33,40,47,54,61,68,75,82,90,97,104,111,118,125,132,193,212,130,1];
    const ZLIB_DYNAMIC: &[u8] = &[120,218,99,96,231,19,149,81,214,50,180,176,119,243,13,137,73,206,42,172,168,111,235,157,50,123,209,202,13,59,246,31,59,123,229,246,163,151,31,190,51,115,9,74,42,168,235,153,218,56,123,5,70,196,167,229,150,214,52,119,77,156,49,127,217,218,45,187,15,157,188,120,227,254,179,183,95,24,32,198,24,89,58,184,251,133,66,141,233,155,58,103,241,170,141,80,99,94,125,252,193,194,45,4,53,198,59,40,50,33,61,15,106,204,242,117,91,247,28,62,5,53,134,131,95,76,86,69,27,106,76,74,118,81,101,67,59,212,152,3,199,207,93,189,243,24,106,140,162,134,190,153,173,11,212,152,218,150,238,73,51,23,64,141,185,249,224,249,187,175,140,80,99,172,28,61,252,195,98,161,198,76,155,187,100,245,166,157,80,99,62,253,100,229,17,150,130,26,19,28,149,152,145,95,6,53,102,253,182,189,71,78,95,130,26,35,32,46,167,170,99,12,53,38,167,184,170,177,163,31,106,204,137,243,215,238,62,121,13,53,70,211,192,220,206,213,7,106,76,107,207,228,89,11,87,64,141,121,248,226,253,55,38,78,168,49,78,158,1,225,113,169,80,99,230,45,93,179,121,215,65,168,49,191,216,120,69,164,149,160,198,68,39,101,22,148,215,65,141,217,190,239,232,153,203,183,160,198,72,200,171,233,154,88,67,141,41,169,110,234,156,48,29,106,204,133,235,247,158,190,249,12,53,6,18,153,80,99,32,145,9,53,6,18,153,80,99,32,145,9,53,6,18,153,80,99,144,211,68,52,114,154,216,142,156,38,36,144,211,68,9,114,154,184,128,156,38,12,145,211,68,47,114,154,120,137,156,38,188,144,211,196,50,228,52,193,142,156,38,146,145,211,196,126,228,52,161,128,156,38,106,144,211,196,13,228,52,97,137,156,38,166,34,167,137,143,200,105,34,8,154,38,0,193,212,130,1];
    const ZLIB_FIXED_REPETITIVE: &[u8] = &[120,1,43,200,44,73,84,72,206,201,44,72,202,79,44,74,81,200,200,44,46,201,47,170,84,40,24,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,21,30,124,194,0,142,46,197,196];
    const ZLIB_DYNAMIC_REPETITIVE: &[u8] = &[120,218,237,200,177,13,192,32,12,0,176,87,242,26,109,7,34,33,17,1,75,191,239,27,29,236,209,149,167,197,61,178,174,217,214,19,61,247,153,235,141,210,90,107,173,181,214,90,107,173,181,214,90,107,173,181,214,90,107,173,181,214,90,255,175,63,142,46,197,196];

    fn rgba(width: u32, height: u32, pixels: Vec<u8>) -> RgbaImage {
        RgbaImage::new(width, height, pixels).unwrap()
    }

    /// テスト用 DIB を組み立てる (pixels は top-down の RGBA)。
    fn make_dib(width: u32, height: u32, bit_count: u16, top_down: bool, pixels: &[u8]) -> Vec<u8> {
        let stride = (((width * bit_count as u32) + 31) / 32 * 4) as usize;
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&(width as i32).to_le_bytes());
        let signed_height = if top_down {
            -(height as i32)
        } else {
            height as i32
        };
        dib.extend_from_slice(&signed_height.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&bit_count.to_le_bytes());
        dib.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        dib.extend_from_slice(&((stride * height as usize) as u32).to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]);
        for row in 0..height as usize {
            let y = if top_down { row } else { height as usize - 1 - row };
            let mut written = 0usize;
            for x in 0..width as usize {
                let px = &pixels[(y * width as usize + x) * 4..][..4];
                dib.extend_from_slice(&[px[2], px[1], px[0]]);
                written += 3;
                if bit_count == 32 {
                    dib.push(px[3]);
                    written += 1;
                }
            }
            // 行パディングはゴミ値で埋め、読まれていないことを確かめる
            while written < stride {
                dib.push(0xEE);
                written += 1;
            }
        }
        dib
    }

    #[test]
    fn crc_and_adler_vectors() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
        assert_eq!(adler32(b""), 1);
    }

    #[test]
    fn dib24_bottom_up_and_top_down() {
        // 3x2 (24bpp では行 9 バイト → ストライド 12 バイト)
        let pixels: Vec<u8> = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, // 上段
            10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, // 下段
        ];
        for top_down in [false, true] {
            let dib = make_dib(3, 2, 24, top_down, &pixels);
            let image = dib_to_rgba(&dib).unwrap();
            assert_eq!((image.width, image.height), (3, 2));
            assert_eq!(image.pixels, pixels, "top_down={top_down}");
        }
    }

    #[test]
    fn dib32_alpha_zero_means_opaque_but_real_alpha_kept() {
        // 全ピクセル α=0 (未初期化の典型) → 不透明
        let mut pixels = vec![10, 20, 30, 0, 40, 50, 60, 0];
        let dib = make_dib(2, 1, 32, false, &pixels);
        let image = dib_to_rgba(&dib).unwrap();
        assert_eq!(image.pixels, vec![10, 20, 30, 255, 40, 50, 60, 255]);
        // 1 つでも α が入っていればそのまま保持
        pixels[3] = 128;
        let dib = make_dib(2, 1, 32, false, &pixels);
        let image = dib_to_rgba(&dib).unwrap();
        assert_eq!(image.pixels, pixels);
    }

    #[test]
    fn dib_v5_bitfields_alpha_trusted() {
        // BITMAPV5HEADER (124) + BI_BITFIELDS、BGRA マスク、α=0 の単画素
        let mut dib = Vec::new();
        dib.extend_from_slice(&124u32.to_le_bytes());
        dib.extend_from_slice(&1i32.to_le_bytes());
        dib.extend_from_slice(&1i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
        dib.extend_from_slice(&4u32.to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]); // 解像度・色数
        dib.extend_from_slice(&0x00FF_0000u32.to_le_bytes()); // R
        dib.extend_from_slice(&0x0000_FF00u32.to_le_bytes()); // G
        dib.extend_from_slice(&0x0000_00FFu32.to_le_bytes()); // B
        dib.extend_from_slice(&0xFF00_0000u32.to_le_bytes()); // A
        dib.resize(124, 0);
        dib.extend_from_slice(&[30, 20, 10, 0]); // B,G,R,A
        let image = dib_to_rgba(&dib).unwrap();
        // α マスク明示時は全透明をそのまま保持する
        assert_eq!(image.pixels, vec![10, 20, 30, 0]);
    }

    #[test]
    fn dib_bitfields_40_custom_masks() {
        // 40 バイトヘッダ + マスク 3 つ。並びが RGBX (既定と逆) の例
        let mut dib = Vec::new();
        dib.extend_from_slice(&40u32.to_le_bytes());
        dib.extend_from_slice(&1i32.to_le_bytes());
        dib.extend_from_slice(&1i32.to_le_bytes());
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&32u16.to_le_bytes());
        dib.extend_from_slice(&3u32.to_le_bytes());
        dib.extend_from_slice(&4u32.to_le_bytes());
        dib.extend_from_slice(&[0u8; 16]);
        dib.extend_from_slice(&0x0000_00FFu32.to_le_bytes()); // R は最下位
        dib.extend_from_slice(&0x0000_FF00u32.to_le_bytes());
        dib.extend_from_slice(&0x00FF_0000u32.to_le_bytes());
        dib.extend_from_slice(&[10, 20, 30, 99]); // R,G,B,X
        let image = dib_to_rgba(&dib).unwrap();
        assert_eq!(image.pixels, vec![10, 20, 30, 255]);
    }

    #[test]
    fn rgba_dib_roundtrip() {
        let pixels: Vec<u8> = (0..3 * 2 * 4).map(|i| (i * 37 % 256) as u8).collect();
        let image = rgba(3, 2, pixels);
        let dib = rgba_to_dib(&image).unwrap();
        assert_eq!(le_u32(&dib, 0), Some(40));
        assert_eq!(le_u16(&dib, 14), Some(32));
        assert_eq!(dib_to_rgba(&dib).unwrap(), image);
    }

    #[test]
    fn png_roundtrip_opaque_uses_rgb_alpha_uses_rgba() {
        let opaque = rgba(2, 2, vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 1, 2, 3, 255]);
        let png = encode_png(&opaque).unwrap();
        assert_eq!(png[25], 2, "不透明はカラータイプ2 (RGB)");
        assert_eq!(decode_png(&png).unwrap(), opaque);

        let mut translucent = opaque.clone();
        translucent.pixels[3] = 254;
        let png = encode_png(&translucent).unwrap();
        assert_eq!(png[25], 6, "α ありはカラータイプ6 (RGBA)");
        assert_eq!(decode_png(&png).unwrap(), translucent);

        let single = rgba(1, 1, vec![9, 8, 7, 6]);
        assert_eq!(decode_png(&encode_png(&single).unwrap()).unwrap(), single);
    }

    #[test]
    fn png_roundtrip_large_pattern_compresses() {
        // スクリーンショット風: 平坦な領域 + グラデーション
        let (width, height) = (256u32, 256u32);
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                if y < 32 {
                    pixels.extend_from_slice(&[240, 240, 240, 255]);
                } else {
                    pixels.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 128, 255]);
                }
            }
        }
        let image = rgba(width, height, pixels);
        let png = encode_png(&image).unwrap();
        assert!(
            png.len() < (width * height * 3) as usize / 4,
            "圧縮が効いていない: {} bytes",
            png.len()
        );
        assert_eq!(decode_png(&png).unwrap(), image);
    }

    #[test]
    fn png_roundtrip_incompressible() {
        // 乱数風データ (stored フォールバック含め往復できること)
        let (width, height) = (128u32, 128u32);
        let mut state = 0x1234_5678u32;
        let mut next = move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        let pixels: Vec<u8> = (0..width * height * 4).map(|_| next()).collect();
        let image = rgba(width, height, pixels);
        let png = encode_png(&image).unwrap();
        assert_eq!(decode_png(&png).unwrap(), image);
    }

    #[test]
    fn decode_pillow_fixtures() {
        let image = decode_png(PNG_PALETTE_TRNS).unwrap();
        assert_eq!((image.width, image.height), (3, 2));
        assert_eq!(image.pixels, PNG_PALETTE_TRNS_EXPECTED);

        let image = decode_png(PNG_GRAY1).unwrap();
        assert_eq!((image.width, image.height), (10, 2));
        assert_eq!(image.pixels, PNG_GRAY1_EXPECTED);

        // 16bit は上位バイトを取る (0x8080 → 128)。Pillow の RGBA 変換は
        // 255 で飽和するため、期待値は手書きする
        let image = decode_png(PNG_GRAY16).unwrap();
        assert_eq!(
            image.pixels,
            vec![0, 0, 0, 255, 128, 128, 128, 255, 255, 255, 255, 255]
        );

        let image = decode_png(PNG_LA).unwrap();
        assert_eq!(image.pixels, PNG_LA_EXPECTED);

        let image = decode_png(PNG_RGB_TRNS).unwrap();
        assert_eq!(image.pixels, PNG_RGB_TRNS_EXPECTED);
    }

    #[test]
    fn decode_gradient_and_interlaced_fixtures() {
        let image = decode_png(PNG_RGB_GRADIENT).unwrap();
        assert_eq!((image.width, image.height), (64, 48));
        let mut expected = Vec::new();
        for y in 0..48u32 {
            for x in 0..64u32 {
                expected.extend_from_slice(&[
                    (x * 4 % 256) as u8,
                    (y * 5 % 256) as u8,
                    ((x ^ y) * 3 % 256) as u8,
                    255,
                ]);
            }
        }
        assert_eq!(image.pixels, expected);

        // Adam7 手組みフィクスチャ (Pillow で読み戻し検証済み)
        let image = decode_png(PNG_INTERLACED_RGBA).unwrap();
        assert_eq!((image.width, image.height), (13, 11));
        let mut expected = Vec::new();
        for y in 0..11u32 {
            for x in 0..13u32 {
                expected.extend_from_slice(&[
                    (x * 19 % 256) as u8,
                    (y * 23 % 256) as u8,
                    ((x + y) * 7 % 256) as u8,
                    (255 - (x * 3 % 128)) as u8,
                ]);
            }
        }
        assert_eq!(image.pixels, expected);
    }

    #[test]
    fn decode_manual_bit_depth_fixtures() {
        assert_eq!(
            decode_png(PNG_GRAY2).unwrap().pixels,
            vec![0, 0, 0, 255, 85, 85, 85, 255, 170, 170, 170, 255, 255, 255, 255, 255]
        );
        assert_eq!(
            decode_png(PNG_GRAY4).unwrap().pixels,
            vec![0, 0, 0, 255, 136, 136, 136, 255, 255, 255, 255, 255]
        );
        assert_eq!(
            decode_png(PNG_PALETTE4).unwrap().pixels,
            vec![0, 255, 0, 255, 0, 0, 255, 255]
        );
        assert_eq!(
            decode_png(PNG_RGB16).unwrap().pixels,
            vec![0x12, 0x80, 0xFF, 255]
        );
        assert_eq!(
            decode_png(PNG_RGBA16).unwrap().pixels,
            vec![255, 0, 128, 64]
        );
        assert_eq!(
            decode_png(PNG_GRAY_TRNS).unwrap().pixels,
            vec![42, 42, 42, 0, 7, 7, 7, 255]
        );
    }

    #[test]
    fn decode_all_filter_types() {
        // フィルタ 0..4 を各行に割り当てた RGB PNG を手組みする。
        // フィルタ済みバイト列はテスト側で独立に計算する。
        let (width, height) = (3usize, 5usize);
        let rows: Vec<Vec<u8>> = (0..height)
            .map(|y| {
                (0..width * 3)
                    .map(|i| ((y * 40 + i * 17) % 256) as u8)
                    .collect()
            })
            .collect();
        let mut raw = Vec::new();
        for (y, row) in rows.iter().enumerate() {
            let filter = y as u8; // 0,1,2,3,4
            raw.push(filter);
            for i in 0..row.len() {
                let a = if i >= 3 { row[i - 3] } else { 0 };
                let b = if y == 0 { 0 } else { rows[y - 1][i] };
                let c = if y == 0 || i < 3 { 0 } else { rows[y - 1][i - 3] };
                let predictor = match filter {
                    0 => 0,
                    1 => a,
                    2 => b,
                    3 => ((a as u16 + b as u16) / 2) as u8,
                    _ => paeth(a as i32, b as i32, c as i32),
                };
                raw.push(row[i].wrapping_sub(predictor));
            }
        }
        let mut png = Vec::new();
        png.extend_from_slice(&PNG_SIGNATURE);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&(width as u32).to_be_bytes());
        ihdr.extend_from_slice(&(height as u32).to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        write_chunk(&mut png, b"IHDR", &ihdr);
        write_chunk(&mut png, b"IDAT", &zlib_compress(&raw));
        write_chunk(&mut png, b"IEND", &[]);
        let image = decode_png(&png).unwrap();
        let mut expected = Vec::new();
        for row in &rows {
            for px in row.chunks_exact(3) {
                expected.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
        assert_eq!(image.pixels, expected);
    }

    #[test]
    fn inflate_zlib_fixtures() {
        let plain: Vec<u8> = (0..800).map(|i| ((i * 7 + i / 13) % 251) as u8).collect();
        assert_eq!(zlib_decompress(ZLIB_STORED, plain.len()).unwrap(), plain);
        assert_eq!(zlib_decompress(ZLIB_DYNAMIC, plain.len()).unwrap(), plain);
        let repetitive = b"pita clipboard history ".repeat(400);
        assert_eq!(
            zlib_decompress(ZLIB_FIXED_REPETITIVE, repetitive.len()).unwrap(),
            repetitive
        );
        assert_eq!(
            zlib_decompress(ZLIB_DYNAMIC_REPETITIVE, repetitive.len()).unwrap(),
            repetitive
        );
        // 自前の圧縮 → 展開の往復 (窓を跨ぐ距離・重なり一致を含む)
        let mut data = plain.clone();
        data.extend_from_slice(&repetitive);
        data.extend_from_slice(&plain);
        let compressed = zlib_compress(&data);
        assert_eq!(zlib_decompress(&compressed, data.len()).unwrap(), data);
    }

    #[test]
    fn data_url_roundtrip_and_validation() {
        let pixels = vec![255, 0, 0, 255, 0, 255, 0, 128];
        let dib = make_dib(2, 1, 32, false, &pixels);
        let url = dib_to_png_data_url(&dib).unwrap();
        assert!(url.starts_with(PNG_DATA_URL_PREFIX));
        let restored = png_data_url_to_dib(&url).unwrap();
        assert_eq!(dib_to_rgba(&restored).unwrap().pixels, pixels);
        let image = png_data_url_to_rgba(&url).unwrap();
        assert_eq!((image.width, image.height), (2, 1));

        // 接頭辞の大文字小文字は問わない
        let upper = url.replacen("data:image/png", "DATA:IMAGE/PNG", 1);
        assert!(data_url_to_png(&upper).is_ok());

        assert_eq!(data_url_to_png("data:image/jpeg;base64,AAAA"), Err(PngError::InvalidDataUrl));
        assert_eq!(data_url_to_png("data:image/png;base64,!!!"), Err(PngError::InvalidDataUrl));
        assert_eq!(data_url_to_png(""), Err(PngError::InvalidDataUrl));
        // base64 としては正しいが PNG でない
        let not_png = format!(
            "{}{}",
            PNG_DATA_URL_PREFIX,
            base64::engine::general_purpose::STANDARD.encode(b"hello")
        );
        assert_eq!(data_url_to_png(&not_png), Err(PngError::InvalidDataUrl));
    }

    #[test]
    fn corrupt_png_never_panics() {
        // 全ての切り捨て位置
        for end in 0..PNG_RGB_GRADIENT.len() {
            let _ = decode_png(&PNG_RGB_GRADIENT[..end]);
        }
        // 決定的な疑似乱数で 1 バイトずつ壊す
        let mut state = 0xDEAD_BEEFu32;
        for _ in 0..2_000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let pos = (state >> 8) as usize % PNG_RGB_GRADIENT.len();
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let mut mutated = PNG_RGB_GRADIENT.to_vec();
            mutated[pos] ^= (state >> 24) as u8 | 1;
            let _ = decode_png(&mutated);
        }
        // CRC 破壊は確実にエラー
        let mut broken = PNG_PALETTE_TRNS.to_vec();
        let last = broken.len() - 1;
        broken[last] ^= 0xFF;
        assert!(matches!(decode_png(&broken), Err(PngError::InvalidPng(_))));
        // 署名破壊
        let mut broken = PNG_PALETTE_TRNS.to_vec();
        broken[0] = 0;
        assert!(decode_png(&broken).is_err());
    }

    #[test]
    fn corrupt_dib_never_panics() {
        let pixels = vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255];
        let dib = make_dib(2, 2, 32, false, &pixels);
        for end in 0..dib.len() {
            let _ = dib_to_rgba(&dib[..end]);
        }
        let mut state = 0x0BAD_F00Du32;
        for _ in 0..2_000 {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let pos = (state >> 8) as usize % dib.len();
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let mut mutated = dib.clone();
            mutated[pos] ^= (state >> 24) as u8 | 1;
            let _ = dib_to_rgba(&mutated);
        }
    }

    #[test]
    fn unsupported_and_oversized_inputs() {
        // 8bpp DIB
        let mut dib = make_dib(1, 1, 24, false, &[0, 0, 0, 255]);
        dib[14] = 8;
        assert!(matches!(dib_to_rgba(&dib), Err(PngError::Unsupported(_))));
        // BI_RLE8 (圧縮=1)
        let mut dib = make_dib(1, 1, 24, false, &[0, 0, 0, 255]);
        dib[16] = 1;
        assert!(matches!(dib_to_rgba(&dib), Err(PngError::Unsupported(_))));
        // 寸法だけ巨大な DIB ヘッダ (確保前に弾く)
        let mut dib = make_dib(1, 1, 32, false, &[0, 0, 0, 255]);
        dib[4..8].copy_from_slice(&16_384i32.to_le_bytes());
        dib[8..12].copy_from_slice(&16_384i32.to_le_bytes());
        assert_eq!(dib_to_rgba(&dib), Err(PngError::TooLarge));
        // 寸法だけ巨大な PNG (IHDR + IEND のみ)
        let mut png = Vec::new();
        png.extend_from_slice(&PNG_SIGNATURE);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&8_000u32.to_be_bytes());
        ihdr.extend_from_slice(&8_000u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        write_chunk(&mut png, b"IHDR", &ihdr);
        write_chunk(&mut png, b"IEND", &[]);
        assert_eq!(decode_png(&png), Err(PngError::TooLarge));
        // data URL 上限超過
        let huge_url = format!("{}{}", PNG_DATA_URL_PREFIX, "A".repeat(MAX_DATA_URL_CHARS));
        assert_eq!(data_url_to_png(&huge_url), Err(PngError::TooLarge));
        // 寸法と画素数が合わない RGBA
        assert!(RgbaImage::new(2, 2, vec![0; 15]).is_err());
        assert!(RgbaImage::new(0, 1, vec![]).is_err());
    }
}
