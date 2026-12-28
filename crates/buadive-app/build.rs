use std::path::PathBuf;

fn main() {
    let source = "../../assets/logo.png";
    println!("cargo:rerun-if-changed={source}");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let logo = image::open(source).unwrap().thumbnail(256, 256).into_rgba8();
    std::fs::write(out.join("logo.rgba"), logo.as_raw()).unwrap();
    // Also works when cross-building for Windows from Linux with mingw-w64.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources(&logo, &out);
    }
}

fn windows_resources(logo: &image::RgbaImage, out: &std::path::Path) {
    let ico = out.join("buadive.ico");
    logo.save(&ico).unwrap();
    winresource::WindowsResource::new()
        .set_icon(ico.to_str().unwrap())
        .set("ProductName", "Hacker Dive")
        .set("FileDescription", "Hacker Dive")
        .set("CompanyName", "Aaditya Shah")
        .set("LegalCopyright", "MIT License. Copyright (c) Ali Sharjeel (BUA Dive) and Aaditya Shah (Hacker Dive)")
        .compile().unwrap();
}
