//! Fetch and verify the selected local captioning model.
use icatalog_media::caption_model::Model;
use std::io::{self, Read};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args_os().skip(1);
    let model = match args.next() {
        Some(key) => Model::parse(key.to_str().ok_or("invalid model name")?)?,
        None => Model::Blip,
    };
    if args.next().is_some() {
        return Err("expected one model name".into());
    }
    fetch(model, &model.directory())
}

fn fetch(model: Model, directory: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(directory)?;
    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(120))
        .build();
    for file in model.files() {
        let destination = directory.join(file.name);
        match file.verify(&destination) {
            Ok(()) => {
                println!("Verified {}", destination.display());
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                return Err(format!(
                    "{}: {e}. Move the existing file aside or set {} to an empty directory.",
                    destination.display(),
                    model.directory_variable()
                )
                .into())
            }
        }
        println!("Downloading {} ({} bytes)", file.name, file.size);
        let url = format!("{}/{}", model.download_base(), file.name);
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
                    "{} appeared during download and failed verification: {e}. Use a separate {}.",
                    destination.display(),
                    model.directory_variable()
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
}
