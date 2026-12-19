//! Opt-in benchmark using public-domain photographs. See ATTRIBUTION.md.
use icatalog_engine::{dispatch_guarded, Context, Outcome, Params};
use icatalog_media::caption_model::Model;
use sha2::{Digest, Sha256};
use std::error::Error;
use std::io::Read;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[path = "benchmark_descriptions/samples.rs"]
mod samples;
use samples::SAMPLES;

fn sample(cache: &Path, name: &str, digest: &str, url: &str) -> Result<Vec<u8>> {
    let file = cache.join(name);
    let missing = !file.try_exists()?;
    let mut bytes = Vec::new();
    if missing {
        if url.starts_with("https://upload.wikimedia.org/") {
            std::thread::sleep(std::time::Duration::from_secs(3));
        }
        ureq::AgentBuilder::new()
            .user_agent(&format!(
                "{}-benchmark/{} (https://github.com/giant-jungle-squirrel/iCatalog-app)",
                icatalog_catalog::APP_NAME,
                env!("CARGO_PKG_VERSION")
            ))
            .https_only(true)
            .timeout(std::time::Duration::from_secs(120))
            .build()
            .get(url)
            .call()
            .map_err(|error| match error {
                ureq::Error::Status(429, _) => format!(
                    "Rate limited fetching {name}. Wait and retry to resume from the cache."
                ),
                error => format!("Downloading {name}: {error}"),
            })?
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
    let mut args = std::env::args_os().skip(1).peekable();
    let model = match args.next_if(|arg| arg != "--original") {
        Some(key) => Model::parse(key.to_str().ok_or("invalid model")?)?,
        None => Model::default(),
    };
    let samples = match (args.next().as_deref(), args.next()) {
        (None, None) => SAMPLES,
        (Some(flag), None) if flag == "--original" => SAMPLES.get(..9).ok_or("missing samples")?,
        _ => {
            return Err(
                "usage: benchmark_descriptions [blip|florence2|smolvlm] [--original]".into(),
            )
        }
    };
    let cache = Path::new("target/description-images");
    std::fs::create_dir_all(cache)?;
    let root = tempfile::tempdir()?;
    let images = root.path().join("images");
    std::fs::create_dir(&images)?;
    let mut queries = Vec::new();
    for (index, &(name, query, digest, url)) in samples.iter().enumerate() {
        let (_, ext) = name.rsplit_once('.').ok_or("missing extension")?;
        let filename = format!("{index:02}.{ext}");
        std::fs::write(images.join(&filename), sample(cache, name, digest, url)?)?;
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
    let count = samples.len();
    let completed = first.clone();
    let start = Instant::now();
    ctx.set_scan_progress_sink(Some(Arc::new(move |progress| {
        if progress.completed == 1 {
            let _ = completed.set(start.elapsed());
        }
        if progress.completed == 1
            || (progress.completed > 0 && progress.completed.is_multiple_of(5))
        {
            eprintln!(
                "{}/{count} processed in {:.2}s",
                progress.completed,
                start.elapsed().as_secs_f64()
            );
        }
    })));
    let mut all = Params::new();
    all.set("action", "generate")
        .set("all", "true")
        .set("model", model.key());
    let summary = dispatch_guarded(&mut ctx, "describe", &all)?;
    let elapsed = start.elapsed().as_secs_f64();
    println!("{}\n{}", model.id(), summary.render());
    drop(ctx);

    let mut ctx = Context::open_existing(&path)?;
    let mut hits = 0;
    let mut extra = 0;
    let mut words = 0;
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
        if description.model != model.id() {
            return Err(format!("unexpected model for {filename}").into());
        }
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
        words += description.text.split_whitespace().count();
        hits += usize::from(hit);
        extra += rows.len().saturating_sub(usize::from(hit));
        println!(
            "{query:12} {:4}  {}",
            if hit { "hit" } else { "miss" },
            description.text
        );
    }
    let first = first.get().ok_or("missing progress")?.as_secs_f64();
    println!("{:.1} words per caption.", words as f64 / count as f64);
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

#[test]
fn each_query_has_one_distinct_public_fixture() {
    use std::collections::HashSet;
    assert_eq!(SAMPLES.len(), 50);
    let mut queries = HashSet::new();
    let mut names = HashSet::new();
    let mut hashes = HashSet::new();
    for &(name, query, digest, url) in SAMPLES {
        assert!(names.insert(name) && Path::new(name).components().count() == 1);
        assert!(queries.insert(query) && !query.is_empty());
        assert!(hashes.insert(digest) && digest.len() == 64);
        assert!(digest.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(url.starts_with("https://"));
    }
}
