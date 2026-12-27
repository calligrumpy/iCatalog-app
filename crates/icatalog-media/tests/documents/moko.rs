//! Generated archives and synthetic pixels only.
use craft_zip::{Compression, Writer};
use icatalog_media::{moko::extract_preview, prepare_media, supported_extension};

const MANIFEST: &str = r#"{"layers":[{"file":"../ignored"}],"app":"mokobrush","version":25,"codec":"native-half-v3","w":80,"h":40,"preview":{"file":"preview.png","w":8,"h":4}}"#;

fn archive(entries: &[(&str, &[u8])], compression: Compression) -> Vec<u8> {
    let mut writer = Writer::new();
    for (name, bytes) in entries {
        writer.add(name, bytes, compression).unwrap();
    }
    writer.finish().unwrap()
}

fn document(json: &str, png: &[u8]) -> Vec<u8> {
    archive(
        &[("manifest.json", json.as_bytes()), ("preview.png", png)],
        Compression::Stored,
    )
}

#[test]
fn root_png_is_byte_exact_and_canvas_is_independent() {
    let saved = super::png();
    for compression in [Compression::Stored, Compression::Deflated] {
        let bytes = archive(
            &[
                ("packs/0.br", b"opaque"),
                ("nested/preview.png", b"not the preview"),
                ("preview.png", &saved),
                ("manifest.json", MANIFEST.as_bytes()),
            ],
            compression,
        );
        let preview = extract_preview(&bytes).unwrap();
        assert_eq!(preview.png, saved);
        assert_eq!((preview.canvas_width, preview.canvas_height), (80, 40));
        assert_eq!((preview.preview_width, preview.preview_height), (8, 4));
        assert!(supported_extension("MoKo"));
        let prepared = prepare_media(&bytes, "MOKO", 1920).unwrap();
        assert_eq!(prepared.format, "moko");
        assert_eq!(prepared.source, "moko_preview");
        assert_eq!((prepared.width, prepared.height), (Some(80), Some(40)));
        assert_eq!(
            (prepared.thumbnail.width, prepared.thumbnail.height),
            (8, 4)
        );
    }
}

#[test]
fn rejects_ambiguous_or_unobserved_manifests_and_wrong_geometry() {
    let png = super::png();
    for bad in [
        MANIFEST.replace("mokobrush", "other"),
        MANIFEST.replace("25", "26"),
        MANIFEST.replace("native-half-v3", "other"),
        MANIFEST.replace("preview.png", "../preview.png"),
        MANIFEST.replace("80,", "80,\"w\":80,"),
        MANIFEST.replace("4}", "4,\"h\":4}"),
        MANIFEST.replace("80,", "0,"),
        MANIFEST.replace("80,", "80.5,"),
        MANIFEST.replace("80,", "1000001,"),
        MANIFEST.replace("40,", "80,"),
        MANIFEST.replace("8,", "7,"),
        MANIFEST.replace("80,", "4,").replace("40,", "2,"),
        MANIFEST.replace(
            r#"{"file":"preview.png","w":8,"h":4}"#,
            r#"["preview.png",8,4]"#,
        ),
        r#"["mokobrush",25,"native-half-v3",80,40,{"file":"preview.png","w":8,"h":4}]"#.into(),
        format!("{MANIFEST}{{}}"),
        format!("{MANIFEST}{}", " ".repeat(1024 * 1024)),
    ] {
        assert!(
            extract_preview(&document(&bad, &png)).is_err(),
            "accepted {:.160}",
            bad
        );
    }
}

#[test]
fn missing_damaged_or_duplicate_entries_never_trigger_a_fallback() {
    let png = super::png();
    let json = MANIFEST.as_bytes();
    for entries in [
        vec![
            ("manifest.json", json),
            ("packs/preview.png", png.as_slice()),
        ],
        vec![("preview.png", png.as_slice())],
        vec![("manifest.json", json), ("preview.png", b"invalid")],
        vec![("manifest.json", json), ("preview.png", &png[..45])],
    ] {
        assert!(prepare_media(&archive(&entries, Compression::Stored), "moko", 256).is_err());
    }
    let mut duplicate = archive(
        &[
            ("manifest.json", json),
            ("preview.png", &png),
            ("previeX.png", &png),
        ],
        Compression::Stored,
    );
    while let Some(at) = duplicate.windows(11).position(|s| s == b"previeX.png") {
        duplicate[at + 6] = b'w';
    }
    assert!(extract_preview(&duplicate).is_err());
    let bytes = document(MANIFEST, &png);
    for end in 0..bytes.len() {
        assert!(extract_preview(&bytes[..end]).is_err());
    }
    for entry in [json, png.as_slice()] {
        let mut corrupt = bytes.clone();
        let at = bytes.windows(entry.len()).position(|s| s == entry).unwrap();
        corrupt[at + entry.len() - 1] ^= 1;
        assert!(extract_preview(&corrupt).is_err());
    }
}
