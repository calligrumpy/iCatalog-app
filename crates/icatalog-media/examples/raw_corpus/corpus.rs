use icatalog_media::{
    content_hash, decode_preview_rgba, is_raw_extension, prepare_media, GRID_LONG_EDGE,
};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub const MANIFEST: &str = include_str!("manifest.toml");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    license: String,
    sample: Vec<Sample>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub file: String,
    camera: String,
    pixls_id: u32,
    pub sdcb_file: Option<String>,
    pub bytes: u64,
    pub sha256: String,
    expected: Expected,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Expected {
    Preview(Preview),
    Rejected { rejected: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Preview {
    model: Option<String>,
    orientation: Option<i64>,
    original: Option<[i64; 2]>,
    grid: [u32; 2],
    preview: [u32; 2],
    #[serde(default)]
    sensor: bool,
    corners: Option<[u8; 4]>,
}

impl Preview {
    fn source(&self) -> &'static str {
        if self.sensor {
            "rendered"
        } else {
            "raw_preview"
        }
    }
}

// Compare mean RGB in four corner patches, in reading order. Both sizes
// must preserve the same landmarks, allowing a small JPEG tolerance.
fn check_corners(pixels: icatalog_media::DecodedImage, expected: [u8; 4]) -> Result<()> {
    let (w, h) = (pixels.width, pixels.height);
    let image = image::RgbaImage::from_raw(w, h, pixels.rgba).ok_or("invalid decoded pixels")?;
    let (dx, dy) = (w / 4, h / 4);
    if dx == 0 || dy == 0 {
        return Err("rendition too small for corner checks".into());
    }
    for ((x, y), target) in [(0, 0), (w - dx, 0), (0, h - dy), (w - dx, h - dy)]
        .into_iter()
        .zip(expected)
    {
        let mut sum = 0u64;
        for j in y..y + dy {
            for i in x..x + dx {
                let [r, g, b, _] = image.get_pixel_checked(i, j).ok_or("missing pixel")?.0;
                sum += u64::from(r) + u64::from(g) + u64::from(b);
            }
        }
        let mean = sum / (3 * u64::from(dx) * u64::from(dy));
        if mean.abs_diff(u64::from(target)) > 5 {
            return Err(
                format!("corner at ({x},{y}) averaged {mean}, expected {target} ±5").into(),
            );
        }
    }
    Ok(())
}

impl Sample {
    fn format(&self) -> &str {
        self.file.rsplit_once('.').map_or("", |(_, ext)| ext)
    }

    fn matches(&self, selector: &str) -> bool {
        let (id, _) = self.file.rsplit_once('.').unwrap_or_default();
        let brand = id.split('-').next().unwrap_or_default();
        [brand, id, &self.file, self.format(), "all"]
            .iter()
            .any(|name| name.eq_ignore_ascii_case(selector))
    }

    fn read_verified(&self, path: &Path) -> Result<Vec<u8>> {
        let info = path.symlink_metadata()?;
        if !info.is_file() || info.len() != self.bytes {
            return Err("expected a regular file of the pinned size".into());
        }
        let mut data = Vec::new();
        File::open(path)?
            .take(self.bytes.saturating_add(1))
            .read_to_end(&mut data)?;
        if content_hash(&data) != format!("sha256:{}", self.sha256) {
            return Err("SHA-256 mismatch".into());
        }
        Ok(data)
    }

    fn test(&self, data: &[u8]) -> Result<()> {
        let ext = self.format().to_ascii_lowercase();
        for edge in [GRID_LONG_EDGE, 1920] {
            let (image, expected) = match (&self.expected, prepare_media(data, &ext, edge)) {
                (
                    Expected::Rejected { rejected },
                    Err(icatalog_media::MediaError::Decode(reason)),
                ) if rejected == &reason => continue,
                (Expected::Rejected { .. }, Ok(_)) => {
                    return Err("unexpected decode success, review the pinned rejection".into())
                }
                (_, Err(error)) => return Err(error.into()),
                (Expected::Preview(expected), Ok(image)) => (image, expected),
            };
            let size = if edge == GRID_LONG_EDGE {
                expected.grid
            } else {
                expected.preview
            };
            let thumb = &image.thumbnail;
            if image.metadata_errors != 0 {
                return Err(format!("{} metadata errors at {edge}", image.metadata_errors).into());
            }
            let pixels = decode_preview_rgba(&thumb.bytes)?;
            if image.format != ext
                || image.source != expected.source()
                || (image.width, image.height) != expected.original.map(|[w, h]| (w, h)).unzip()
                || pixels.width.max(pixels.height) > edge
                || [pixels.width, pixels.height] != size
                || image.exif.model != expected.model
                || image.exif.orientation != expected.orientation
                || thumb.orientation_applied != matches!(expected.orientation, Some(1..=8))
                || (i64::from(pixels.width), i64::from(pixels.height))
                    != (thumb.width, thumb.height)
            {
                return Err(format!(
                    "unexpected {edge} result: {} {} {}x{}, original {:?}x{:?}, model {:?}, orientation {:?}, applied {}",
                    image.format,
                    image.source,
                    pixels.width,
                    pixels.height,
                    image.width, image.height, image.exif.model,
                    image.exif.orientation, thumb.orientation_applied
                )
                .into());
            }
            if let Some(corners) = expected.corners {
                check_corners(pixels, corners)?;
            }
        }
        Ok(())
    }
}

fn safe_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphabetic())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

fn select(text: &str, selector: &str) -> Result<Vec<Sample>> {
    let manifest: Manifest = toml::from_str(text)?;
    if manifest.license != "CC0-1.0" {
        return Err("expected CC0-1.0 samples".into());
    }
    let mut files = HashSet::new();
    let mut ids = HashSet::new();
    let mut hashes = HashSet::new();
    for s in &manifest.sample {
        if !safe_name(&s.file)
            || s.sdcb_file.as_ref().is_some_and(|f| !safe_name(f))
            || !is_raw_extension(s.format())
            || s.camera.trim().is_empty()
            || !(1..=512 * 1024 * 1024).contains(&s.bytes)
            || s.sha256.len() != 64
            || !s
                .sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            || !files.insert(s.file.to_ascii_lowercase())
            || !ids.insert(s.pixls_id)
            || !hashes.insert(&s.sha256)
        {
            return Err(format!("invalid or duplicate RAW sample: {}", s.file).into());
        }
    }
    let cases: Vec<_> = manifest
        .sample
        .into_iter()
        .filter(|s| s.matches(selector))
        .collect();
    if cases.is_empty() {
        return Err(format!("no pinned RAW samples for {selector:?}. See task raw:list").into());
    }
    Ok(cases)
}

pub fn check_directory(path: &Path) -> Result<()> {
    if !path.symlink_metadata()?.is_dir() {
        return Err(format!("expected a directory, refusing links: {}", path.display()).into());
    }
    Ok(())
}

pub fn run(
    cache: &Path,
    manifest: &str,
    args: &[String],
    mut download: impl FnMut(&Sample, &Path, bool) -> Result<PathBuf>,
) -> Result<()> {
    let mut args = args.iter().map(String::as_str);
    let action = args.next().ok_or("expected list, fetch, test or clean")?;
    let mut rest = args.peekable();
    let rsync = action == "fetch" && rest.next_if_eq(&"--rsync").is_some();
    let selector = rest.next();
    if !matches!(action, "list" | "fetch" | "test" | "clean")
        || rest.next().is_some()
        || (action == "fetch" && selector.is_none())
    {
        return Err("usage: list|test|clean [selector] or fetch [--rsync] <selector>".into());
    }
    let cases = select(manifest, selector.unwrap_or("all"))?;
    if action == "fetch" {
        match fs::create_dir(cache) {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(e.into()),
            _ => {}
        }
    }
    match cache.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        _ => check_directory(cache)?,
    }
    let mut decoded = 0;
    let mut rejected = 0;
    for case in cases {
        let path = cache.join(&case.file);
        let present = match path.symlink_metadata() {
            Ok(info) if info.is_file() => true,
            Ok(_) => return Err(format!("refusing non-file: {}", path.display()).into()),
            Err(e) if e.kind() == ErrorKind::NotFound => false,
            Err(e) => return Err(e.into()),
        };
        match action {
            "list" => println!(
                "{}  {}  {} bytes  pixls #{}  {}",
                case.file,
                case.camera,
                case.bytes,
                case.pixls_id,
                if present { "present" } else { "missing" }
            ),
            "clean" => {
                if present {
                    fs::remove_file(&path)?;
                    println!("removed {}", case.file);
                }
            }
            "fetch" if !present => {
                println!("fetching {} ({} bytes)", case.file, case.bytes);
                let stage = tempfile::tempdir_in(cache)?;
                let input = download(&case, stage.path(), rsync)?;
                let data = case
                    .read_verified(&input)
                    .map_err(|e| format!("{} download: {e}", case.file))?;
                let mut output = tempfile::NamedTempFile::new_in(cache)?;
                output.write_all(&data)?;
                output.persist_noclobber(&path)?;
                println!("verified {}", case.file);
            }
            "test" if !present && selector.is_none() => continue,
            _ => {
                if !present {
                    return Err(format!(
                        "missing {}. Run task raw:fetch -- {}",
                        case.file, case.file
                    )
                    .into());
                }
                let data = case.read_verified(&path).map_err(|e| {
                    format!(
                        "{}: {e}. Check the file, then run task raw:clean -- {} and fetch again",
                        path.display(),
                        case.file
                    )
                })?;
                if action == "test" {
                    case.test(&data)
                        .map_err(|e| format!("{}: {e}", case.file))?;
                    match case.expected {
                        Expected::Preview(expected) => {
                            decoded += 1;
                            let [gw, gh] = expected.grid;
                            let [pw, ph] = expected.preview;
                            println!(
                                "{}: PASS {} grid {gw}×{gh}, preview {pw}×{ph}",
                                case.file,
                                expected.source()
                            );
                        }
                        Expected::Rejected { rejected: reason } => {
                            rejected += 1;
                            println!("{}: KNOWN REJECTION ({reason})", case.file);
                        }
                    }
                } else {
                    println!("cached and verified {}", case.file);
                }
            }
        }
    }
    if action == "test" {
        if decoded == 0 && rejected == 0 {
            return Err("no cached samples. Run task raw:fetch -- <selector> first".into());
        }
        println!("Decoded {decoded}, known rejections {rejected}");
    }
    Ok(())
}
