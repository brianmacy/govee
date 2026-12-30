use std::fmt::Write;
use std::path::Path;

use anyhow::{Context, Result};
use govee_core::scene::{Scene, entries};

/// Yours first, as in `govee-ctl`: the first scene of a name wins. Govee's
/// library is not in the repository, so a build may lack it.
const SCENE_FILES: [(&str, bool); 2] = [("custom_scenes.yaml", true), ("scenes.yaml", false)];

fn main() -> Result<()> {
    embuild::espidf::sysenv::output();
    // See src/crash.rs.
    println!("cargo:rustc-link-arg=-Wl,--wrap=esp_panic_handler");
    // build.sh sets this to the package version and the git commit.
    println!("cargo:rerun-if-env-changed=FIRMWARE_VERSION");
    let version = std::env::var("FIRMWARE_VERSION")
        .unwrap_or_else(|_| concat!(env!("CARGO_PKG_VERSION"), "-dev").to_string());
    println!("cargo:rustc-env=FIRMWARE_VERSION={version}");
    let out = Path::new(&std::env::var("OUT_DIR")?).join("scenes.rs");
    std::fs::write(out, scenes()?)?;
    Ok(())
}

/// The scene files as a Rust table, each scene still as YAML text.
fn scenes() -> Result<String> {
    let mut code = "pub static BUILTIN: &[Builtin] = &[\n".to_string();
    let mut names = Vec::new();
    for (file, required) in SCENE_FILES {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(file);
        println!("cargo:rerun-if-changed={}", path.display());
        if !required && !path.exists() {
            continue;
        }
        let text = std::fs::read_to_string(&path).with_context(|| format!("reading {file}"))?;
        for yaml in entries(&text)? {
            let scene: Scene = serde_yaml_ng::from_str(&yaml)?;
            let name = scene.name.to_lowercase();
            if names.contains(&name) {
                continue;
            }
            names.push(name);
            writeln!(
                code,
                "Builtin {{ name: {:?}, category: {:?}, rotate: {}, yaml: {yaml:?} }},",
                scene.name, scene.category, scene.rotate
            )?;
        }
    }
    code.push_str("];\n");
    Ok(code)
}
