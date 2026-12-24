//! exe リソース（アイコン＋マニフェスト）を .res として生成し、
//! リンカへ渡す。
//!
//! アイコンはバイナリのためリポジトリに置けず、インストーラーと
//! 同じ `installer/icon.ico.b64`（certutil 形式テキスト）を正とする。
//! 変換は src/icon_resource.rs（lib 側でテスト済み）を include して使う。
//! rc.exe / embed-resource 等の外部ツール・クレートには依存しないので、
//! CI（MSVC）でもローカル（GNU、Wine 確認用）でも同じ手順で埋め込める。
//!
//! マニフェストも同じ .res に入れる（以前の /MANIFEST:EMBED は廃止。
//! .res と併用するとリソース節が競合しうるため）。

include!("src/icon_resource.rs");

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=installer/icon.ico.b64");
    println!("cargo:rerun-if-changed=src/icon_resource.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let b64 = std::fs::read_to_string(format!("{dir}/installer/icon.ico.b64"))
        .expect("installer/icon.ico.b64 を読めません");
    let ico = decode_certutil_base64(&b64).expect("icon.ico.b64 の復号に失敗");
    let manifest =
        std::fs::read(format!("{dir}/app.manifest")).expect("app.manifest を読めません");
    let res = build_res(&ico, &manifest).expect(".res の生成に失敗");
    let res_path = format!("{out_dir}/pita-icon.res");
    std::fs::write(&res_path, res).expect(".res を書けません");
    // MSVC の link.exe は .res を直接受け付ける。GNU ld は受け付けないため
    // windres で COFF オブジェクトへ変換する（GNU リンクには元々 mingw
    // ツールチェーンが要るので、windres も同じ場所にある想定）。
    // 変換できない環境ではアイコン無しでビルドを通し、警告を出す。
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        let obj_path = format!("{out_dir}/pita-icon.o");
        let windres = std::env::var("WINDRES")
            .unwrap_or_else(|_| "x86_64-w64-mingw32-windres".to_string());
        let status = std::process::Command::new(&windres)
            .args(["-i", &res_path, "-o", &obj_path, "-O", "coff"])
            .status();
        match status {
            Ok(status) if status.success() => {
                println!("cargo:rustc-link-arg-bins={obj_path}");
            }
            other => {
                println!(
                    "cargo:warning=windres ({windres}) でアイコンを変換できませんでした ({other:?})。exe アイコン無しで続けます"
                );
            }
        }
    } else {
        println!("cargo:rustc-link-arg-bins={res_path}");
    }
}
