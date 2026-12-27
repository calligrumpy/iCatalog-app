//! Fetch and verify the selected local caption or semantic search model.
use icatalog_media::caption_model::{Model, ModelFile};
use icatalog_media::siglip2;
use std::io::{self, Read};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let key = args.next().unwrap_or_else(|| "blip".into());
    if args.next().is_some() {
        return Err("expected one model name".into());
    }
    if key == "siglip2" {
        return fetch_files(
            &siglip2::directory(),
            siglip2::DIRECTORY_VARIABLE,
            siglip2::DOWNLOAD_BASE,
            siglip2::FILES,
        );
    }
    let model = Model::parse(key.to_str().ok_or("invalid model name")?)?;
    fetch(model, &model.directory())
}

fn fetch(model: Model, directory: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    fetch_files(
        directory,
        model.directory_variable(),
        model.download_base(),
        model.files().map(|file| (file.name, file)),
    )
}

fn fetch_files(
    directory: &std::path::Path,
    variable: &str,
    base: &str,
    files: impl IntoIterator<Item = (&'static str, ModelFile)>,
) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(directory)?;
    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(120))
        .build();
    for (remote, file) in files {
        let destination = directory.join(file.name);
        match file.verify(&destination) {
            Ok(()) => {
                println!("Verified {}", destination.display());
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                let path = destination.display();
                return Err(format!(
                    "{path}: {e}. Move the file aside or set {variable} to an empty directory."
                )
                .into());
            }
        }
        println!("Downloading {} ({} bytes)", file.name, file.size);
        let url = format!("{base}/{remote}");
        let mut reader = agent
            .get(&url)
            .call()?
            .into_reader()
            .take(file.size.saturating_add(1));
        let mut staged = tempfile::NamedTempFile::new_in(directory)?;
        io::copy(&mut reader, &mut staged)?;
        staged.as_file().sync_all()?;
        file.verify(staged.path())?;
        if let Err(error) = staged.persist_noclobber(&destination) {
            if error.error.kind() != io::ErrorKind::AlreadyExists {
                return Err(error.into());
            }
            file.verify(&destination).map_err(|e| {
                format!(
                    "{} appeared during download and failed verification: {e}. Use a separate {variable}.",
                    destination.display()
                )
            })?;
        }
        println!("Installed {}", destination.display());
    }
    Ok(())
}

#[test]
fn rejects_another_models_files_before_network_access() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tokenizer.json");
    std::fs::write(&path, "different tokenizer").unwrap();
    for model in [Model::Blip, Model::Florence2, Model::SmolVlm] {
        assert!(fetch(model, dir.path()).is_err());
    }
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "different tokenizer"
    );
    let path = dir.path().join("textual-tokenizer.json");
    std::fs::write(&path, "invalid").unwrap();
    assert!(fetch_files(
        dir.path(),
        siglip2::DIRECTORY_VARIABLE,
        siglip2::DOWNLOAD_BASE,
        siglip2::FILES
    )
    .is_err());
    assert_eq!(std::fs::read_to_string(path).unwrap(), "invalid");
}
