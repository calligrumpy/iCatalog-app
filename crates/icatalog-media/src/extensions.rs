//! File discovery only. The media adapter validates the contents of each candidate.

const IMAGES: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif", "avif",
];
const DOCUMENTS: &[&str] = &[
    "svg",
    "cdr",
    "fh11",
    "psd",
    "psb",
    "kra",
    "ora",
    "afphoto",
    "afdesign",
    "afpub",
    "af",
    "eps",
    "pdf",
    "indd",
    "indt",
    "ai",
    "pcraft",
    "vectorcraft",
    "ecproj",
    "clip",
    "reb",
    "ptg",
    "moko",
    "procreate",
    "procraft",
];
const RAW: &[&str] = &[
    "dng", "cr2", "cr3", "crw", "nef", "nrw", "arw", "sr2", "srf", "pef", "raf", "rwl", "rw2",
    "orf", "srw", "mrw", "erf", "mef", "mos", "3fr", "fff", "dcr", "kdc", "raw",
];

/// Extensions whose camera containers are read for saved previews before sensor decoding.
pub fn is_raw_extension(ext: &str) -> bool {
    RAW.iter()
        .any(|candidate| candidate.eq_ignore_ascii_case(ext))
}

/// Candidate extensions without the leading dot, including recognised documents
/// for which the adapter may report an unavailable preview.
pub fn supported_extension(ext: &str) -> bool {
    IMAGES
        .iter()
        .chain(DOCUMENTS)
        .any(|candidate| candidate.eq_ignore_ascii_case(ext))
        || is_raw_extension(ext)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    const GUIDE: &str = include_str!("../../../docs/media-support.md");

    // Only the Extensions column is machine-checked. Prose, links and examples
    // elsewhere in the guide can mention extensions freely.
    fn extensions_in(section: &str) -> BTreeSet<&'static str> {
        let heading = format!("## {section}");
        let mut rows = GUIDE
            .lines()
            .skip_while(|line| *line != heading)
            .skip(1)
            .take_while(|line| !line.starts_with("## "))
            .filter(|line| line.starts_with('|'));
        let header = rows
            .next()
            .unwrap_or_else(|| panic!("missing table in {heading}"));
        let column = header
            .split('|')
            .position(|cell| cell.trim() == "Extensions")
            .unwrap_or_else(|| panic!("missing Extensions column in {heading}"));
        let mut found = BTreeSet::new();
        for row in rows.skip(1) {
            let cell = row.split('|').nth(column).expect("missing extensions cell");
            assert!(!cell.trim().is_empty(), "empty extensions cell in {row}");
            for token in cell.split_whitespace() {
                let ext = token
                    .strip_prefix("`.")
                    .and_then(|s| s.strip_suffix('`'))
                    .unwrap_or_else(|| panic!("invalid extension {token} in {heading}"));
                assert!(found.insert(ext), "duplicate .{ext} in {heading}");
            }
        }
        assert!(!found.is_empty(), "no extensions in {heading}");
        found
    }

    #[test]
    fn documented_extensions_match_importer() {
        let mut seen = BTreeSet::new();
        for (section, registry, raw) in [
            ("Standard images", IMAGES, false),
            ("Creative documents", DOCUMENTS, false),
            ("Camera RAW", RAW, true),
        ] {
            let documented = extensions_in(section);
            let expected: BTreeSet<_> = registry.iter().copied().collect();
            assert!(
                documented == expected,
                "docs/media-support.md ({section}): missing {:?}, unexpected {:?}",
                &expected - &documented,
                &documented - &expected
            );
            for &ext in registry {
                assert!(seen.insert(ext), "duplicate .{ext} in the importer");
                for spelling in [ext.to_owned(), ext.to_ascii_uppercase()] {
                    assert!(supported_extension(&spelling), "{spelling}");
                    assert_eq!(is_raw_extension(&spelling), raw, "{spelling}");
                }
            }
        }
        let counts = format!(
            "iCatalog recognises {} file extensions, including {} for camera RAW.",
            seen.len(),
            RAW.len()
        );
        assert!(
            GUIDE
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains(&counts),
            "update the summary in docs/media-support.md: {counts}"
        );
        for ext in extensions_in("Unsupported formats") {
            assert!(
                !supported_extension(ext),
                "move .{ext} out of Unsupported formats"
            );
        }
    }
}
