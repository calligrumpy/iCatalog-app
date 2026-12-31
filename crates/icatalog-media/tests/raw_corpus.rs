//! Exercise the developer commands without downloading anything.
#![cfg(test)]

#[path = "../examples/raw_corpus/corpus.rs"]
mod corpus;
#[path = "../examples/raw_corpus/transfer.rs"]
mod transfer;

use corpus::{run, Result, Sample, MANIFEST};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn offline(_: &Sample, _: &Path, _: bool) -> Result<PathBuf> {
    panic!("unexpected transfer")
}

fn args(words: &str) -> Vec<String> {
    words.split_whitespace().map(str::to_owned).collect()
}

fn fixture() -> (String, Vec<u8>) {
    let mut bytes = b"FUJIFILMCCD-RAW ".to_vec();
    bytes.extend([0; 40]);
    image::codecs::jpeg::JpegEncoder::new(&mut bytes)
        .encode(&[90; 8 * 4 * 3], 8, 4, image::ExtendedColorType::Rgb8)
        .unwrap();
    (
        format!(
            r#"
license = "CC0-1.0"
[[sample]]
file = "Test-card.RAF"
camera = "Test"
pixls_id = 1
bytes = {}
sha256 = "{}"
expected = {{grid = [8,4], preview = [8,4]}}
"#,
            bytes.len(),
            icatalog_media::content_hash(&bytes).trim_start_matches("sha256:")
        ),
        bytes,
    )
}

#[test]
fn selectors_filter_before_any_transfer() {
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path().join("samples");
    for selector in [
        "canon",
        "CR2",
        "Canon-EOS-D60",
        "Sony-a7III.ARW",
        "dng",
        "Sigma",
        "all",
    ] {
        run(
            &cache,
            MANIFEST,
            &args(&format!("list {selector}")),
            offline,
        )
        .unwrap();
    }
    for invalid in [
        "fetch",
        "fetch --rsync",
        "list invalid",
        "clean all extra",
        "fetch xyz",
        "test",
    ] {
        assert!(run(&cache, MANIFEST, &args(invalid), offline).is_err());
    }
    assert!(!cache.exists());
    run(
        &cache,
        MANIFEST,
        &args("fetch --rsync sRf"),
        |s, _, rsync| {
            assert!(rsync);
            assert_eq!(s.file, "Sony-DSC-F828.SRF");
            Err("interrupted".into())
        },
    )
    .unwrap_err();
    assert_eq!(fs::read_dir(cache).unwrap().count(), 0);
}

#[test]
fn verifies_before_publication_and_on_reuse_then_cleans_only_selected_files() {
    let (manifest, bytes) = fixture();
    let dir = tempfile::tempdir().unwrap();
    let cache = dir.path();
    let file = cache.join("Test-card.RAF");
    let keep = cache.join("other.raf");
    fs::write(&keep, b"unrelated").unwrap();
    for data in [vec![0; bytes.len()], vec![0; 1], bytes.clone()] {
        let result = run(cache, &manifest, &args("fetch test"), |_, stage, rsync| {
            assert!(!rsync);
            let path = stage.join("test");
            fs::write(&path, &data)?;
            Ok(path)
        });
        assert_eq!(result.is_ok(), data == bytes);
        assert_eq!(file.exists(), data == bytes);
    }
    run(cache, &manifest, &args("fetch all"), offline).unwrap();
    run(cache, &manifest, &args("test"), offline).unwrap();
    let corners = manifest.replace("grid =", "corners = [90,90,90,90], grid =");
    run(cache, &corners, &args("test"), offline).unwrap();
    for wrong in [
        corners.replace("90,90,90,90", "90,90,90,60"),
        manifest.replace("grid =", "sensor = true, grid ="),
        manifest.replace("grid =", "original = [8,4], grid ="),
        manifest.replace("grid =", "orientation = 6, grid ="),
        manifest.replace("[8,4]", "[4,8]"),
        manifest.replace("grid = [8,4], preview = [8,4]", "rejected = \"unexpected\""),
    ] {
        assert!(run(cache, &wrong, &args("test"), offline).is_err());
    }
    fs::write(&file, vec![1; bytes.len()]).unwrap();
    for cmd in ["test", "fetch raf"] {
        assert!(run(cache, &manifest, &args(cmd), offline)
            .unwrap_err()
            .to_string()
            .contains("SHA-256"));
    }
    run(cache, &manifest, &args("clean raf"), offline).unwrap();
    assert!(!file.exists());
    assert_eq!(fs::read(keep).unwrap(), b"unrelated");
    assert!(run(cache, &manifest, &args("test all"), offline).is_err());
}

#[test]
fn manifest_and_rsync_paths_are_constrained() {
    let (manifest, _) = fixture();
    let dir = tempfile::tempdir().unwrap();
    for invalid in [
        manifest.replace("CC0-1.0", "unknown"),
        manifest.replace("Test-card", "../Test-card"),
        manifest.replace("Test-card", "C:\\card"),
        manifest.replace("pixls_id", "sdcb_file = \"../other.dng\"\npixls_id"),
        manifest.replace("pixls_id", "sdcb_file = \"file?query\"\npixls_id"),
        manifest.replace("sha256 = \"", "sha256 = \"x"),
    ] {
        assert!(run(dir.path(), &invalid, &args("fetch all"), offline).is_err());
    }
    let index = "00 *wrong.raf\n01 *./Brand/Model A/real.RAF\n";
    assert_eq!(
        transfer::find_path(index, "01").unwrap(),
        "Brand/Model A/real.RAF"
    );
    for bad in [
        "02 *wrong",
        "01 *../escape",
        "01  /abs",
        "01 *C:/drive",
        "01 *a\\b",
    ] {
        assert!(transfer::find_path(bad, "01").is_err());
    }
}

#[cfg(unix)]
#[test]
fn links_and_racing_destinations_are_preserved() {
    use std::os::unix::fs::symlink;
    let (manifest, bytes) = fixture();
    let root = tempfile::tempdir().unwrap();
    let cache = root.path().join("cache");
    let original = root.path().join("original");
    fs::write(&original, &bytes).unwrap();
    symlink(root.path(), &cache).unwrap();
    assert!(run(&cache, &manifest, &args("fetch all"), offline).is_err());
    let cache = root.path();
    let dest = cache.join("Test-card.RAF");
    run(cache, &manifest, &args("fetch all"), |_, stage, _| {
        let temp = stage.join("test");
        fs::write(&temp, &bytes)?;
        symlink(&original, &dest)?;
        Ok(temp)
    })
    .unwrap_err();
    for cmd in ["fetch all", "clean", "test"] {
        assert!(run(cache, &manifest, &args(cmd), offline).is_err());
    }
    assert!(dest.is_symlink());
    assert_eq!(fs::read(original).unwrap(), bytes);
}

#[test]
#[ignore = "requires a local rsync executable, never accesses the network"]
fn local_rsync_follows_only_the_selected_file() {
    let (manifest, bytes) = fixture();
    let digest = icatalog_media::content_hash(&bytes);
    let root = tempfile::tempdir().unwrap();
    let dest = tempfile::tempdir().unwrap();
    let sub = root.path().join("Camera");
    fs::create_dir(&sub).unwrap();
    fs::write(sub.join("Other.RAF"), b"other").unwrap();
    #[cfg(unix)]
    {
        fs::write(root.path().join("original"), &bytes).unwrap();
        std::os::unix::fs::symlink("../original", sub.join("One file.RAF")).unwrap();
    }
    #[cfg(not(unix))]
    fs::write(sub.join("One file.RAF"), &bytes).unwrap();
    fs::write(
        root.path().join("filelist.sha256"),
        format!(
            "{} *Camera/One file.RAF\n",
            digest.trim_start_matches("sha256:")
        ),
    )
    .unwrap();
    let source = format!("{}/", root.path().display());
    let mut archive = transfer::Source::new(&source);
    run(
        dest.path(),
        &manifest,
        &args("fetch --rsync raf"),
        |s, d, r| archive.fetch(s, d, r),
    )
    .unwrap();
    assert_eq!(fs::read(dest.path().join("Test-card.RAF")).unwrap(), bytes);
    assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 1);
}
