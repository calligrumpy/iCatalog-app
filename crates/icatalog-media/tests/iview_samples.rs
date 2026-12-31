//! The standard suite needs no installed converters or virtual machine.
#![cfg(test)]

#[path = "../examples/iview_samples/generate.rs"]
mod generate;

use generate::{build, select};
use std::{collections::HashSet, fs};

#[test]
fn selects_only_named_recipes_once() {
    let cases = select(&["all".into()]).unwrap();
    assert_eq!(cases.len(), 47);
    let names: HashSet<_> = cases.iter().map(|c| c.name).collect();
    assert_eq!(names.len(), cases.len());
    for name in names {
        assert!(name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)));
    }
    assert_eq!(select(&["starter".into()]).unwrap().len(), 5);
    let portable = select(&["portable".into()]).unwrap();
    assert_eq!(portable.len(), 42);
    assert!(portable
        .iter()
        .all(|c| !matches!(c.writer(), "sips" | "textutil")));
    let mix = select(&["AUDIO".into(), "noise.wav".into(), "GIF".into()]).unwrap();
    assert_eq!(mix.len(), 12);
    assert_eq!(mix.iter().filter(|c| c.name == "noise.wav").count(), 1);
    assert!(select(&["jpg".into(), "../outside".into()]).is_err());
}

#[test]
fn fresh_runs_keep_only_selected_inputs_and_matching_checksums() {
    let root = tempfile::tempdir().unwrap();
    let cases = select(&["txt".into(), "xml".into()]).unwrap();
    let dir = build(root.path(), &cases).unwrap();
    let catalogue = dir.join("catalogues/mixed.ivc");
    fs::write(&catalogue, b"preserve").unwrap();
    let second = build(root.path(), &cases).unwrap();
    assert_ne!(dir, second);
    assert_eq!(fs::read(catalogue).unwrap(), b"preserve");
    assert_eq!(fs::read_dir(dir.join("originals")).unwrap().count(), 2);
    let bytes = fs::read(dir.join("iview-samples.zip")).unwrap();
    let mut zip = craft_zip::Archive::open(
        &bytes,
        craft_zip::Limits {
            max_entries: 4,
            max_total_bytes: 8192,
        },
    )
    .unwrap();
    let mut sums = String::new();
    for name in ["originals/card.txt", "originals/card.xml"] {
        let input = fs::read(dir.join(name)).unwrap();
        assert_eq!(zip.read(name, 4096).unwrap().unwrap(), input);
        let hash = icatalog_media::content_hash(&input);
        sums.push_str(&format!(
            "{}  {name}\n",
            hash.strip_prefix("sha256:").unwrap()
        ));
    }
    assert_eq!(
        zip.read("SHA256SUMS", 4096).unwrap().unwrap(),
        sums.as_bytes()
    );
    assert_eq!(fs::read_to_string(dir.join("SHA256SUMS")).unwrap(), sums);
    let sheet = fs::read_to_string(dir.join("cases.tsv")).unwrap();
    assert_eq!(sheet.lines().count(), 3);
    assert_eq!(
        zip.read("cases.tsv", 4096).unwrap().unwrap(),
        sheet.as_bytes()
    );
}

#[cfg(unix)]
#[test]
fn refuses_linked_output_root() {
    let root = tempfile::tempdir().unwrap();
    let link = root.path().join("link");
    std::os::unix::fs::symlink(root.path(), &link).unwrap();
    assert!(build(&link, &select(&["txt".into()]).unwrap()).is_err());
}

#[test]
#[ignore = "requires ImageMagick 7, FFmpeg and macOS utilities for the full set"]
fn generated_samples_match_reader_coverage() {
    let root = tempfile::tempdir().unwrap();
    let cases = select(&[]).unwrap();
    let dir = build(root.path(), &cases).unwrap();
    assert_eq!(
        fs::read_dir(dir.join("originals")).unwrap().count(),
        cases.len()
    );
    for case in cases {
        let name = case.name;
        let path = dir.join("originals").join(name);
        if name == "card.rtfd" {
            assert!(path.join("TXT.rtf").is_file());
            continue;
        }
        let data = fs::read(path).unwrap();
        assert!(!data.is_empty());
        let ext = name.rsplit('.').next().unwrap();
        if icatalog_media::supported_extension(ext) {
            for edge in [256, 1920] {
                let result = icatalog_media::prepare_media(&data, ext, edge);
                if name == "card.eps" {
                    assert!(result.is_err());
                } else {
                    let prepared = result.unwrap_or_else(|e| panic!("{name}: {e}"));
                    let image =
                        icatalog_media::decode_preview_rgba(&prepared.thumbnail.bytes).unwrap();
                    assert!(image.width.max(image.height) <= edge);
                }
            }
        }
    }
}
