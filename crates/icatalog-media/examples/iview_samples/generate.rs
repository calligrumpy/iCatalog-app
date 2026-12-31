use craft_zip::{Compression, Writer};
use std::{
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy)]
enum Recipe {
    Image(&'static str),
    Jp2,
    AppleImage(&'static str),
    Text(&'static str),
    AppleText,
    Audio(&'static str),
    Video(&'static str),
}

use Recipe::*;

pub struct Case {
    pub name: &'static str,
    recipe: Recipe,
}

const fn case(name: &'static str, recipe: Recipe) -> Case {
    Case { name, recipe }
}

const HTML: &str = "<!doctype html><title>Card</title><p>Red above blue</p>\n";
const TEXT: &str = "Card 01\nRed above blue.\n";
const CARD: &str = "reference/card.png";
const SQUARE: &str = "reference/square.png";
const STARTER: &[&str] = &[
    "card.jpg",
    "card.pict",
    "motion.mov",
    "noise.wav",
    "card.doc",
];

// Only these fixed recipes become filenames and command arguments.
const CASES: &[Case] = &[
    case("card.jpg", Image("")),
    case("card.png", Image("")),
    case("card.bmp", Image("")),
    case("card.tif", Image("")),
    case("card.gif", Image("")),
    case("card.tga", Image("")),
    case("card.sgi", Image("")),
    case("card.psd", Image("")),
    case("card.eps", Image("")),
    case("card.ps", Image("")),
    case(
        "card.pcd",
        Image("-resize 768x512 -background white -gravity center -extent 768x512"),
    ),
    case("saved-preview.eps", Image("")),
    case("card.pict", Image("-resize 160")),
    case("card.ico", Image("")),
    case("flip.gif", Image("")),
    case("card.jp2", Jp2),
    case("card.icns", AppleImage("icns")),
    case("card.pdf", AppleImage("pdf")),
    case("card.txt", Text(TEXT)),
    case("card.xml", Text("<card id=\"01\">Red above blue</card>\n")),
    case("card.html", Text(HTML)),
    case("card.asp", Text(HTML)),
    case("card.php", Text(HTML)),
    case("card.rtf", AppleText),
    case("card.rtfd", AppleText),
    case("card.doc", AppleText),
    case("noise.wav", Audio("-c:a pcm_s16le")),
    case("broadcast.wav", Audio("-c:a pcm_s16le -write_bext 1")),
    case("noise.aiff", Audio("-c:a pcm_s16be")),
    case("noise.aifc", Audio("-c:a adpcm_ima_qt -f aiff")),
    case("noise.caf", Audio("-c:a pcm_s16le")),
    case("noise.au", Audio("-ar 8000 -c:a pcm_mulaw")),
    case("noise.mp3", Audio("-c:a libmp3lame")),
    case("noise.m4a", Audio("-c:a aac")),
    case("noise.aac", Audio("-c:a aac -f adts")),
    case("noise.wma", Audio("-c:a wmav2")),
    case("motion.mov", Video("-c:v mjpeg")),
    case("motion.avi", Video("-c:v mpeg4 -vtag DIVX")),
    case("motion.mp4", Video("-c:v mpeg4")),
    case("motion.m4v", Video("-c:v mpeg4 -f ipod")),
    case("motion.mpg", Video("-c:v mpeg1video")),
    case("motion.vob", Video("-c:v mpeg2video -f vob")),
    case("motion.wmv", Video("-c:v wmv2")),
    case("motion.3gp", Video("-vf scale=176:144 -c:v h263")),
    case("motion.3g2", Video("-vf scale=176:144 -c:v h263")),
    case(
        "motion.dv",
        Video("-vf scale=720:576 -c:v dvvideo -pix_fmt yuv420p"),
    ),
    case("motion.swf", Video("-c:v flv -f swf")),
];

impl Case {
    pub fn group(&self) -> &'static str {
        match self.recipe {
            Image(_) | Jp2 | AppleImage(_) => "images",
            Text(_) | AppleText => "text",
            Audio(_) => "audio",
            Video(_) => "video",
        }
    }

    pub fn writer(&self) -> &'static str {
        match self.recipe {
            Image(_) => "magick",
            Text(_) => "Rust",
            AppleText => "textutil",
            AppleImage(_) => "sips",
            Audio(_) | Video(_) | Jp2 => "ffmpeg",
        }
    }

    fn extension(&self) -> &'static str {
        self.name.rsplit('.').next().unwrap_or_default()
    }

    fn matches(&self, key: &str) -> bool {
        match key {
            "all" => true,
            "portable" => !matches!(self.recipe, AppleText | AppleImage(_)),
            "starter" => STARTER.contains(&self.name),
            _ => key == self.group() || key == self.name || key == self.extension(),
        }
    }
}

pub fn select(keys: &[String]) -> Result<Vec<&'static Case>> {
    let mut selected = Vec::new();
    for key in keys {
        let key = key.to_ascii_lowercase();
        if !CASES.iter().any(|case| case.matches(&key)) {
            return Err(format!("unknown sample {key:?}, try task samples:list").into());
        }
        selected.push(key);
    }
    if selected.is_empty() {
        selected.push(
            if cfg!(target_os = "macos") {
                "all"
            } else {
                "portable"
            }
            .into(),
        );
    }
    Ok(CASES
        .iter()
        .filter(|case| selected.iter().any(|key| case.matches(key)))
        .collect())
}

fn run(dir: &Path, tool: &str, args: &[&str]) -> Result<()> {
    let status = Command::new(tool)
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .map_err(|e| format!("cannot run {tool}: {e}"))?;
    if !status.success() {
        return Err(
            format!("{tool} failed ({status}), check available writers and encoders").into(),
        );
    }
    Ok(())
}

fn render(dir: &Path, case: &Case) -> Result<()> {
    let output = format!("originals/{}", case.name);
    let dest = output.as_str();
    match case.recipe {
        Text(content) => fs::write(dir.join(dest), content)?,
        AppleText => run(
            dir,
            "textutil",
            &[
                "-convert",
                case.extension(),
                "-output",
                dest,
                "reference/card.txt",
            ],
        )?,
        AppleImage(fmt) => {
            let source = if fmt == "icns" { SQUARE } else { CARD };
            run(dir, "sips", &["-s", "format", fmt, source, "--out", dest])?;
        }
        Image(options) => {
            match case.name {
                "flip.gif" => run(
                    dir,
                    "magick",
                    &[
                        "-delay", "50", CARD, "(", CARD, "-flop", ")", "-loop", "0", dest,
                    ],
                )?,
                "card.ico" => run(dir, "magick", &[SQUARE, dest])?,
                "saved-preview.eps" => run(dir, "magick", &[CARD, &format!("EPSI:{dest}")])?,
                _ => {
                    let mut args = vec![CARD];
                    args.extend(options.split_ascii_whitespace());
                    args.extend(["-type", "TrueColor", "-strip", dest]);
                    run(dir, "magick", &args)?;
                }
            }
            if case.name == "card.pict" {
                run(dir, "magick", &[dest, "reference/pict-roundtrip.png"])?;
            }
        }
        recipe @ (Jp2 | Audio(_) | Video(_)) => {
            let mut args = vec!["-v", "error", "-n"];
            match recipe {
                Audio(codec) => {
                    args.extend(["-f", "lavfi", "-i", "anoisesrc=r=44100:d=2:a=0.02:seed=42"]);
                    args.extend(codec.split_ascii_whitespace());
                }
                Video(codec) => {
                    args.extend([
                        "-f",
                        "lavfi",
                        "-i",
                        "testsrc2=size=320x240:rate=25:duration=2",
                    ]);
                    args.extend(codec.split_ascii_whitespace());
                }
                _ => args.extend([
                    "-i",
                    CARD,
                    "-c:v",
                    "jpeg2000",
                    "-format",
                    "jp2",
                    "-frames:v",
                    "1",
                ]),
            }
            args.push(dest);
            run(dir, "ffmpeg", &args)?;
            run(
                dir,
                "ffmpeg",
                &["-v", "error", "-xerror", "-i", dest, "-f", "null", "-"],
            )?;
            if case.name == "motion.mov" {
                run(
                    dir,
                    "ffmpeg",
                    &[
                        "-v",
                        "error",
                        "-n",
                        "-ss",
                        "1",
                        "-i",
                        dest,
                        "-frames:v",
                        "1",
                        "reference/one-second.png",
                    ],
                )?;
            }
        }
    }
    Ok(())
}

fn references(dir: &Path, cases: &[&Case]) -> Result<Vec<&'static str>> {
    let mut refs = Vec::new();
    if cases.iter().any(|c| c.group() == "images") {
        let card = image::RgbImage::from_fn(320, 200, |x, y| {
            image::Rgb(if x < 80 && y < 40 {
                [255, 0, 0]
            } else if x.abs_diff(240).pow(2) + y.abs_diff(145).pow(2) <= 900 {
                [0, 0, 128]
            } else {
                [255, 255, 255]
            })
        });
        card.save(dir.join(CARD))?;
        refs.push(CARD);
        if cases
            .iter()
            .any(|c| matches!(c.name, "card.ico" | "card.icns"))
        {
            let mut square = image::RgbImage::from_pixel(128, 128, image::Rgb([255, 255, 255]));
            let scaled =
                image::imageops::resize(&card, 128, 80, image::imageops::FilterType::Lanczos3);
            image::imageops::replace(&mut square, &scaled, 0, 24);
            square.save(dir.join(SQUARE))?;
            refs.push(SQUARE);
        }
    }
    if cases.iter().any(|c| matches!(c.recipe, AppleText)) {
        fs::write(dir.join("reference/card.txt"), TEXT)?;
        refs.push("reference/card.txt");
    }
    for (name, path) in [
        ("card.pict", "reference/pict-roundtrip.png"),
        ("motion.mov", "reference/one-second.png"),
    ] {
        if cases.iter().any(|c| c.name == name) {
            refs.push(path);
        }
    }
    Ok(refs)
}

fn package(dir: &Path, cases: &[&Case], refs: &[&str]) -> Result<()> {
    let mut sheet =
        String::from("File\tGroup\tWriter\tiView import\tThumbnail\tMedia view\tOffline\n");
    let mut paths = Vec::new();
    for case in cases {
        sheet.push_str(&format!(
            "{}\t{}\t{}\t\t\t\t\n",
            case.name,
            case.group(),
            case.writer()
        ));
        let mut name = format!("originals/{}", case.name);
        if case.name == "card.rtfd" {
            name.push_str("/TXT.rtf");
        }
        paths.push(name);
    }
    fs::write(dir.join("cases.tsv"), &sheet)?;
    paths.extend(refs.iter().map(|s| s.to_string()));
    let mut archive = Writer::new();
    let mut sums = String::new();
    let mut remaining = 64 * 1024 * 1024u64;
    for name in paths {
        let path = dir.join(&name);
        let info = path.symlink_metadata()?;
        if !info.is_file() || info.len() == 0 || info.len() > remaining {
            return Err(format!("invalid or oversized sample {name}").into());
        }
        let mut bytes = Vec::new();
        File::open(&path)?
            .take(remaining + 1)
            .read_to_end(&mut bytes)?;
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .ok_or("samples exceed 64 MiB")?;
        if bytes.len() as u64 != info.len() {
            return Err(format!("changed while reading {name}").into());
        }
        let digest = icatalog_media::content_hash(&bytes);
        sums.push_str(&format!(
            "{}  {name}\n",
            digest.trim_start_matches("sha256:")
        ));
        archive.add(&name, &bytes, Compression::Stored)?;
    }
    fs::write(dir.join("SHA256SUMS"), &sums)?;
    archive.add("SHA256SUMS", sums.as_bytes(), Compression::Stored)?;
    archive.add("cases.tsv", sheet.as_bytes(), Compression::Stored)?;
    fs::write(dir.join("iview-samples.zip"), archive.finish()?)?;
    Ok(())
}

pub fn build(root: &Path, cases: &[&Case]) -> Result<PathBuf> {
    if !root.symlink_metadata()?.is_dir() || cases.is_empty() {
        return Err("expected a real output directory and at least one sample".into());
    }
    let workspace = tempfile::Builder::new().prefix("iview-").tempdir_in(root)?;
    let dir = workspace.path();
    for name in ["originals", "reference", "catalogues"] {
        fs::create_dir(dir.join(name))?;
    }
    let refs = references(dir, cases)?;
    for case in cases {
        render(dir, case).map_err(|e| format!("{}: {e}", case.name))?;
    }
    package(dir, cases, &refs)?;
    Ok(workspace.keep())
}
