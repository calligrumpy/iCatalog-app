use icatalog_media::icons::{mac_png, windows_ico};
use std::{env, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../packaging/icons/app-icon.svg");
    let out = PathBuf::from(env::var_os("OUT_DIR").ok_or("missing Cargo output directory")?);
    match env::var("CARGO_CFG_TARGET_OS")?.as_str() {
        "macos" => fs::write(out.join("icatalog-dock.png"), mac_png(256)?)?,
        "windows" => {
            println!("cargo:rerun-if-changed=app.rc");
            fs::write(out.join("icatalog.ico"), windows_ico()?)?;
            embed_resource::compile_for(
                "app.rc",
                ["icatalog-ui"],
                embed_resource::ParamsIncludeDirs([out]),
            )
            .manifest_required()?;
        }
        _ => {}
    }
    Ok(())
}
