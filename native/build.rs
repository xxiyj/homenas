fn main() {
    println!("cargo:rerun-if-changed=../public");
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("icon.ico")
            .set("ProductName", "HomeNAS")
            .set("FileDescription", "HomeNAS portable private cloud")
            .set("OriginalFilename", "HomeNAS.exe")
            .set_manifest_file("app.manifest")
            .compile()
            .expect("Windows resource compilation failed");
    }
}
