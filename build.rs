// Embed Info.plist so macOS allows Bluetooth access (it kills processes that use
// Bluetooth without NSBluetoothAlwaysUsageDescription).
fn main() {
    println!("cargo:rerun-if-changed=Info.plist");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let plist = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Info.plist");
        let arg = format!("-Wl,-sectcreate,__TEXT,__info_plist,{}", plist.display());
        println!("cargo:rustc-link-arg-bins={arg}");
        println!("cargo:rustc-link-arg-examples={arg}");
    }
}
