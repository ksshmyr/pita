// exe へ埋め込む Windows リソース（.res）の生成。
//
// アイコン（.ico）はバイナリのため snapshot push でリポジトリへ
// 置けない。インストーラーと同じく `installer/icon.ico.b64`
// （certutil 形式のテキスト）を正とし、ビルド時に build.rs が
// ここで .ico → .res へ変換してリンカへ渡す。外部クレート
// （embed-resource / winres）や rc.exe には依存しない。
//
// マニフェスト（app.manifest）も同じ .res に RT_MANIFEST として
// 入れる。以前は MSVC リンカの /MANIFEST:EMBED で埋めていたが、
// .res と併用するとリソース節が競合しうるため一本化した。
// GNU ターゲット（Wine 確認用ビルド）でも同じ .res が使える。
//
// このファイルは build.rs からも `include!` されるため、
// crate 内の他モジュールへ依存してはいけない。

/// RT_ICON
const RT_ICON: u16 = 3;
/// RT_GROUP_ICON
const RT_GROUP_ICON: u16 = 14;
/// RT_MANIFEST
const RT_MANIFEST: u16 = 24;
/// CREATEPROCESS_MANIFEST_RESOURCE_ID
const MANIFEST_ID: u16 = 1;
/// アイコングループの ID（Explorer は最も小さい ID のグループを使う）
const GROUP_ID: u16 = 1;
// MEMORYFLAGS: MOVEABLE(0x0010) | PURE(0x0020) | DISCARDABLE(0x1000)
const FLAGS_ICON: u16 = 0x1030;
// マニフェストは DISCARDABLE にしない
const FLAGS_MANIFEST: u16 = 0x0030;

/// certutil 形式（`-----BEGIN CERTIFICATE-----` 付き base64）を復号する。
/// ヘッダ・フッタ行と空白は読み飛ばす。
pub fn decode_certutil_base64(text: &str) -> Result<Vec<u8>, String> {
    let mut digits: Vec<u8> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with("-----") {
            continue;
        }
        for byte in line.bytes() {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' => break,
                _ => return Err(format!("base64 に使えない文字: {:?}", byte as char)),
            };
            digits.push(value);
        }
    }
    if digits.len() % 4 == 1 {
        return Err("base64 の長さが不正です".to_string());
    }
    let mut out = Vec::with_capacity(digits.len() * 3 / 4);
    for chunk in digits.chunks(4) {
        let mut acc: u32 = 0;
        for i in 0..4 {
            acc = (acc << 6) | chunk.get(i).copied().unwrap_or(0) as u32;
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Ok(out)
}

struct IcoEntry {
    width: u8,
    height: u8,
    colors: u8,
    planes: u16,
    bit_count: u16,
    image: Vec<u8>,
}

fn parse_ico(ico: &[u8]) -> Result<Vec<IcoEntry>, String> {
    let u16le = |at: usize| -> Result<u16, String> {
        ico.get(at..at + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .ok_or_else(|| "ico が途中で切れています".to_string())
    };
    let u32le = |at: usize| -> Result<u32, String> {
        ico.get(at..at + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| "ico が途中で切れています".to_string())
    };
    if u16le(0)? != 0 || u16le(2)? != 1 {
        return Err("ico のヘッダが不正です（reserved/type）".to_string());
    }
    let count = u16le(4)? as usize;
    if count == 0 {
        return Err("ico に画像がありません".to_string());
    }
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let at = 6 + i * 16;
        let size = u32le(at + 8)? as usize;
        let offset = u32le(at + 12)? as usize;
        let image = ico
            .get(offset..offset + size)
            .ok_or_else(|| "ico の画像データが範囲外です".to_string())?
            .to_vec();
        entries.push(IcoEntry {
            width: *ico.get(at).ok_or("ico が途中で切れています")?,
            height: *ico.get(at + 1).ok_or("ico が途中で切れています")?,
            colors: *ico.get(at + 2).ok_or("ico が途中で切れています")?,
            planes: u16le(at + 4)?,
            bit_count: u16le(at + 6)?,
            image,
        });
    }
    Ok(entries)
}

/// .res の1レコードを書く。ヘッダは DWORD 境界、データ末尾も揃える。
fn write_resource(
    out: &mut Vec<u8>,
    type_id: u16,
    name_id: u16,
    memory_flags: u16,
    data: &[u8],
) {
    while out.len() % 4 != 0 {
        out.push(0);
    }
    let header_size: u32 = 32;
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    // TYPE / NAME は序数形式（0xFFFF + ID）
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&type_id.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&name_id.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    out.extend_from_slice(&memory_flags.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // LanguageId（中立）
    out.extend_from_slice(&0u32.to_le_bytes()); // Version
    out.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(data);
}

/// .ico とマニフェストから .res 全体を作る。
pub fn build_res(ico: &[u8], manifest: &[u8]) -> Result<Vec<u8>, String> {
    let entries = parse_ico(ico)?;
    let mut out: Vec<u8> = Vec::new();
    // 先頭の空レコード（.res の約束）
    out.extend_from_slice(&0u32.to_le_bytes()); // DataSize
    out.extend_from_slice(&32u32.to_le_bytes()); // HeaderSize
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0xFFFFu16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);

    // 各画像を RT_ICON として（ID は 1..）
    for (i, entry) in entries.iter().enumerate() {
        write_resource(&mut out, RT_ICON, (i + 1) as u16, FLAGS_ICON, &entry.image);
    }
    // RT_GROUP_ICON: ICONDIR + GRPICONDIRENTRY（末尾が nID の14バイト形式）
    let mut group: Vec<u8> = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    for (i, entry) in entries.iter().enumerate() {
        group.push(entry.width);
        group.push(entry.height);
        group.push(entry.colors);
        group.push(0);
        group.extend_from_slice(&entry.planes.to_le_bytes());
        group.extend_from_slice(&entry.bit_count.to_le_bytes());
        group.extend_from_slice(&(entry.image.len() as u32).to_le_bytes());
        group.extend_from_slice(&((i + 1) as u16).to_le_bytes());
    }
    write_resource(&mut out, RT_GROUP_ICON, GROUP_ID, FLAGS_ICON, &group);
    // マニフェスト
    write_resource(&mut out, RT_MANIFEST, MANIFEST_ID, FLAGS_MANIFEST, manifest);
    // 末尾も DWORD 境界まで詰める（llvm-cvtres 等が末尾不足で弾くため）
    while out.len() % 4 != 0 {
        out.push(0);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ico() -> Vec<u8> {
        // 16x16 と 256x256(0表記) の2画像。画像本体はダミー
        let img1 = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
        let img2 = vec![0x89, b'P', b'N', b'G', 4, 5, 6, 7, 8];
        let mut ico = Vec::new();
        ico.extend_from_slice(&0u16.to_le_bytes());
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&2u16.to_le_bytes());
        let offset1 = 6 + 16 * 2;
        let offset2 = offset1 + img1.len();
        for (dim, img, offset) in [(16u8, &img1, offset1), (0u8, &img2, offset2)] {
            ico.push(dim);
            ico.push(dim);
            ico.push(0);
            ico.push(0);
            ico.extend_from_slice(&0u16.to_le_bytes()); // planes
            ico.extend_from_slice(&32u16.to_le_bytes()); // bit count
            ico.extend_from_slice(&(img.len() as u32).to_le_bytes());
            ico.extend_from_slice(&(offset as u32).to_le_bytes());
        }
        ico.extend_from_slice(&img1);
        ico.extend_from_slice(&img2);
        ico
    }

    /// .res をレコード単位に読み戻す（テスト用）。
    fn read_res(res: &[u8]) -> Vec<(u16, u16, Vec<u8>)> {
        let mut records = Vec::new();
        let mut at = 0usize;
        while at + 32 <= res.len() {
            let data_size =
                u32::from_le_bytes(res[at..at + 4].try_into().unwrap()) as usize;
            let header_size =
                u32::from_le_bytes(res[at + 4..at + 8].try_into().unwrap()) as usize;
            let type_id = u16::from_le_bytes(res[at + 10..at + 12].try_into().unwrap());
            let name_id = u16::from_le_bytes(res[at + 14..at + 16].try_into().unwrap());
            let data = res[at + header_size..at + header_size + data_size].to_vec();
            if !(data_size == 0 && type_id == 0) {
                records.push((type_id, name_id, data));
            }
            at += header_size + data_size;
            while at % 4 != 0 {
                at += 1;
            }
        }
        records
    }

    #[test]
    fn certutil_base64_round_trip() {
        // "pita" = cGl0YQ==、改行・ヘッダ付き
        let text = "-----BEGIN CERTIFICATE-----\ncGl0\nYQ==\n-----END CERTIFICATE-----\n";
        assert_eq!(decode_certutil_base64(text).unwrap(), b"pita");
        assert_eq!(decode_certutil_base64("YQ==").unwrap(), b"a");
        assert_eq!(decode_certutil_base64("YWI=").unwrap(), b"ab");
        assert!(decode_certutil_base64("Y!").is_err());
        assert!(decode_certutil_base64("Y").is_err());
    }

    #[test]
    fn res_contains_icons_group_and_manifest() {
        let ico = sample_ico();
        let manifest = b"<assembly/>";
        let res = build_res(&ico, manifest).unwrap();
        let records = read_res(&res);
        assert_eq!(records.len(), 4);
        assert_eq!((records[0].0, records[0].1), (RT_ICON, 1));
        assert_eq!(records[0].2, [0x89, b'P', b'N', b'G', 1, 2, 3]);
        assert_eq!((records[1].0, records[1].1), (RT_ICON, 2));
        assert_eq!((records[2].0, records[2].1), (RT_GROUP_ICON, 1));
        // グループ: ヘッダ6 + 14*2、2件目の nID は2、256は0表記のまま
        let group = &records[2].2;
        assert_eq!(group.len(), 6 + 14 * 2);
        assert_eq!(u16::from_le_bytes(group[4..6].try_into().unwrap()), 2);
        assert_eq!(group[6], 16);
        assert_eq!(group[6 + 14], 0);
        assert_eq!(
            u16::from_le_bytes(group[6 + 14 + 12..6 + 14 + 14].try_into().unwrap()),
            2
        );
        assert_eq!((records[3].0, records[3].1), (RT_MANIFEST, 1));
        assert_eq!(records[3].2, manifest);
    }

    #[test]
    fn broken_ico_is_error_not_panic() {
        assert!(build_res(&[], b"").is_err());
        assert!(build_res(&[0, 0, 2, 0, 1, 0], b"").is_err()); // type=2 はカーソル
        assert!(build_res(&[0, 0, 1, 0, 0, 0], b"").is_err()); // 画像0件
        let mut ico = sample_ico();
        ico.truncate(20);
        assert!(build_res(&ico, b"").is_err());
    }

    #[test]
    fn shipped_icon_b64_decodes_to_ico_with_six_sizes() {
        // リポジトリ同梱の正データが壊れていないこと（CIで最初に落ちる場所）
        let text = include_str!("../installer/icon.ico.b64");
        let ico = decode_certutil_base64(text).unwrap();
        let entries = parse_ico(&ico).unwrap();
        let dims: Vec<u8> = entries.iter().map(|e| e.width).collect();
        assert_eq!(dims, [16, 24, 32, 48, 64, 0]); // 0 = 256
        for entry in &entries {
            assert_eq!(&entry.image[..4], b"\x89PNG");
        }
    }
}
