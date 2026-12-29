//! Builds the panel for SolidCraft, once in German and once in English, so that the program holds
//! it and nobody has to install it apart.
use std::{env, error::Error, fs, path::PathBuf, process::Command};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=panel");
    let here = PathBuf::from(env::var("CARGO_MANIFEST_DIR")?);
    let out = PathBuf::from(env::var("OUT_DIR")?);
    let template = fs::read_to_string(here.join("panel/plugin.json"))?;
    for (at, language) in ["de", "en"].into_iter().enumerate() {
        // `‹Deutsch|English›` in the template.
        let mut manifest = String::new();
        for part in template.split('›') {
            match part.split_once('‹') {
                Some((before, texts)) => {
                    manifest.push_str(before);
                    manifest.push_str(texts.split('|').nth(at).ok_or("a text lacks a language")?);
                }
                None => manifest.push_str(part),
            }
        }
        let file = out.join(format!("panel-{language}.json"));
        fs::write(&file, manifest)?;
        let target = out.join("panel");
        // Settings meant for the program, such as linker flags, do not fit WebAssembly.
        let status = Command::new(env::var("CARGO")?)
            .args([
                "build",
                "--release",
                "--locked",
                "--target",
                "wasm32-unknown-unknown",
            ])
            .arg("--manifest-path")
            .arg(here.join("panel/Cargo.toml"))
            .arg("--target-dir")
            .arg(&target)
            .env("PANEL_MANIFEST", &file)
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("RUSTFLAGS")
            .status()?;
        if !status.success() {
            return Err(
                "the panel was not built; run: rustup target add wasm32-unknown-unknown".into(),
            );
        }
        let module = fs::read(target.join("wasm32-unknown-unknown/release/nabs_panel.wasm"))?;
        let component = wit_component::ComponentEncoder::default()
            .module(&module)?
            .validate(true)
            .encode()?;
        fs::write(out.join(format!("panel-{language}.wasm")), component)?;
    }
    Ok(())
}
