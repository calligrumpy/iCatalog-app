//! Opt-in benchmark using public-domain photographs. See ATTRIBUTION.md.
use icatalog_engine::{dispatch_guarded, Context, Outcome, Params};
use sha2::{Digest, Sha256};
use std::error::Error;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const SAMPLES: &[(&str, &str, &str)] = &[
    (
        "astronaut.png",
        "astronaut",
        "88431cd9653ccd539741b555fb0a46b61558b301d4110412b5bc28b5e3ea6cb5",
    ),
    (
        "camera.png",
        "camera",
        "b0793d2adda0fa6ae899c03989482bff9a42d3d5690fc7e3648f2795d730c23a",
    ),
    (
        "chelsea.png",
        "cat",
        "596aa1e7cb875eb79f437e310381d26b338a81c2da23439704a73c4651e8c4bb",
    ),
    (
        "clock_motion.png",
        "clock",
        "f029226b28b642e80113d86622e9b215ee067a0966feaf5e60604a1e05733955",
    ),
    (
        "coffee.png",
        "coffee",
        "cc02f8ca188b167c775a7101b5d767d1e71792cf762c33d6fa15a4599b5a8de7",
    ),
    (
        "horse.png",
        "horse",
        "c7fb60789fe394c485f842291ea3b21e50d140f39d6dcb5fb9917cc178225455",
    ),
    (
        "hubble_deep_field.jpg",
        "stars",
        "3a19c5dd8a927a9334bb1229a6d63711b1c0c767fb27e2286e7c84a3e2c2f5f4",
    ),
    (
        "rocket.jpg",
        "rocket",
        "c2dd0de7c538df8d111e479619b129464d0269d0ae5fd18ca91d33a7fdfea95c",
    ),
    (
        "Tetons_reflected_in_String_Lake_(48877043197).jpg",
        "mountain",
        "543873beea9993ffabb20687329b779a58b82511523ad31dbee67b9da6dfd4c8",
    ),
];

fn sample(cache: &Path, name: &str, digest: &str) -> Result<Vec<u8>> {
    let file = cache.join(name);
    let url = if name.starts_with("Tetons") {
        format!("https://upload.wikimedia.org/wikipedia/commons/6/61/{name}")
    } else {
        format!("https://raw.githubusercontent.com/scikit-image/scikit-image/v0.24.0/skimage/data/{name}")
    };
    let missing = !file.try_exists()?;
    let mut bytes = Vec::new();
    if missing {
        ureq::AgentBuilder::new()
            .https_only(true)
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .get(&url)
            .call()?
            .into_reader()
            .take(6_000_001)
            .read_to_end(&mut bytes)?;
    } else {
        if !file.symlink_metadata()?.is_file() || file.metadata()?.len() > 6_000_000 {
            return Err(format!("invalid sample {}", file.display()).into());
        }
        std::fs::File::open(&file)?
            .take(6_000_001)
            .read_to_end(&mut bytes)?;
    }
    if format!("{:x}", Sha256::digest(&bytes)) != digest {
        return Err(format!("unexpected SHA-256 for {name}").into());
    }
    if missing {
        use std::io::Write;
        let mut temp = tempfile::NamedTempFile::new_in(cache)?;
        temp.write_all(&bytes)?;
        temp.persist_noclobber(file)?;
    }
    Ok(bytes)
}

fn main() -> Result<()> {
    let cache = Path::new("target/description-images");
    std::fs::create_dir_all(cache)?;
    let root = tempfile::tempdir()?;
    let images = root.path().join("images");
    std::fs::create_dir(&images)?;
    let mut queries = Vec::new();
    for (index, &(name, query, digest)) in SAMPLES.iter().enumerate() {
        let (_, ext) = name.rsplit_once('.').ok_or("missing extension")?;
        let filename = format!("{index:02}.{ext}");
        std::fs::write(images.join(&filename), sample(cache, name, digest)?)?;
        queries.push((filename, query));
    }
    let path = root.path().join("benchmark.icatalog");
    let mut ctx = Context::open(&path)?;
    dispatch_guarded(&mut ctx, "init", &Params::new())?;
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", images.to_str().ok_or("non-UTF8 sample directory")?),
    )?;
    dispatch_guarded(
        &mut ctx,
        "previews",
        Params::new().set("action", "generate"),
    )?;
    std::fs::remove_dir_all(images)?;

    let first = Arc::new(OnceLock::new());
    let completed = first.clone();
    let start = Instant::now();
    ctx.set_scan_progress_sink(Some(Arc::new(move |progress| {
        if progress.completed == 1 {
            let _ = completed.set(start.elapsed());
        }
    })));
    let mut all = Params::new();
    all.set("action", "generate").set("all", "true");
    let summary = dispatch_guarded(&mut ctx, "describe", &all)?;
    let elapsed = start.elapsed().as_secs_f64();
    println!("{}\n{}", icatalog_media::blip::MODEL_ID, summary.render());
    drop(ctx);

    let mut ctx = Context::open_existing(&path)?;
    let mut hits = 0;
    let mut extra = 0;
    for (filename, query) in queries {
        let image = ctx
            .catalog()
            .asset_by_path(
                root.path()
                    .join("images")
                    .join(&filename)
                    .to_str()
                    .ok_or("invalid path")?,
            )?
            .ok_or_else(|| format!("import failed for {filename}"))?;
        let description = ctx
            .catalog()
            .description(image.id)?
            .ok_or_else(|| format!("missing result for {filename}"))?;
        let Outcome::Table { rows, .. } = dispatch_guarded(
            &mut ctx,
            "find",
            Params::new()
                .set("query", query)
                .set("description-only", "true"),
        )?
        else {
            return Err("expected search results".into());
        };
        let hit = rows.iter().any(|row| row.get(1) == Some(&filename));
        hits += usize::from(hit);
        extra += rows.len().saturating_sub(usize::from(hit));
        println!(
            "{query:12} {:4}  {}",
            if hit { "hit" } else { "miss" },
            description.text
        );
    }
    let first = first.get().ok_or("missing progress")?.as_secs_f64();
    let count = SAMPLES.len();
    println!("{hits}/{count} intended hits, {extra} extra matches. First result {first:.2}s, total {elapsed:.2}s.");
    if elapsed > first {
        println!(
            "{:.1} images/minute after first result.",
            60.0 * count.saturating_sub(1) as f64 / (elapsed - first)
        );
    }
    let generation = ctx.catalog().generation()?;
    let repeat = dispatch_guarded(&mut ctx, "describe", &all)?;
    if generation != ctx.catalog().generation()? {
        return Err("unexpected changes on second pass".into());
    }
    println!("Second pass: {}", repeat.render());
    Ok(())
}
