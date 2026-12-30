fn main() {
    embuild::espidf::sysenv::output();
    // build.sh sets this to the package version and the git commit.
    println!("cargo:rerun-if-env-changed=FIRMWARE_VERSION");
    let version = std::env::var("FIRMWARE_VERSION")
        .unwrap_or_else(|_| concat!(env!("CARGO_PKG_VERSION"), "-dev").to_string());
    println!("cargo:rustc-env=FIRMWARE_VERSION={version}");
}
