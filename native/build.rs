//! app.manifest を exe に埋め込む (MSVC リンカの /MANIFEST:EMBED)。
//! 依存クレート (embed-resource 等) を増やさないための最小構成。
//! Linux 上の `cargo check --target x86_64-pc-windows-msvc` ではリンクしないので
//! この引数は検証されず、実機/CI での初回ビルドで要確認 (README 参照)。

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\app.manifest");
    }
}
