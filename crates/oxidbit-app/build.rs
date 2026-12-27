//! Embed the OxidBit icon and version metadata into the Windows executable.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/oxidbit.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/oxidbit.ico");
        res.set("ProductName", "OxidBit");
        res.set(
            "FileDescription",
            "OxidBit — Rust BitTorrent client for Windows",
        );
        res.set("OriginalFilename", "oxidbit.exe");
        res.set("LegalCopyright", "Copyright (c) 2026 Co2Noss");
        res.compile()
            .expect("failed to embed the OxidBit icon resource");
    }
}
