//! Fetch and verify the pinned BLIP Base model for offline inference.
use icatalog_media::blip::{model_dir, TOKENIZER, WEIGHTS};
use std::io::{self, Read};
use std::time::Duration;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    fetch(&model_dir())
}

fn fetch(directory: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all(directory)?;
    let agent = ureq::AgentBuilder::new()
        .https_only(true)
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(120))
        .build();
    for file in [TOKENIZER, WEIGHTS] {
        let destination = directory.join(file.name);
        match file.verify(&destination) {
            Ok(()) => {
                println!("Verified {}", destination.display());
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!(
                "{}: {e}. Move the existing file aside or set ICATALOG_BLIP_DIR to an empty directory.",
                destination.display()
            ).into()),
        }
        println!("Downloading {} ({} bytes)", file.name, file.size);
        let url = format!(
            "https://huggingface.co/Salesforce/blip-image-captioning-base/resolve/82a37760796d32b1411fe092ab5d4e227313294b/{}",
            file.name
        );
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
            file.verify(&destination).map_err(|e| format!(
                "{} appeared during download and failed verification: {e}. Use a separate ICATALOG_BLIP_DIR.",
                destination.display()
            ))?;
        }
        println!("Installed {}", destination.display());
    }
    Ok(())
}

#[test]
fn rejects_another_models_files_before_network_access() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(TOKENIZER.name);
    std::fs::write(&path, "different tokenizer").unwrap();
    assert!(fetch(dir.path()).is_err());
    assert_eq!(
        std::fs::read_to_string(path).unwrap(),
        "different tokenizer"
    );
}
