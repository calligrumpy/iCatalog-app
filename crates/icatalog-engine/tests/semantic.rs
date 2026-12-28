//! Opt-in replay against the same public-domain previews as the SigLIP 2 study.
#![cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]

use icatalog_engine::{dispatch_guarded, Context, Outcome, Params};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[path = "../examples/benchmark_descriptions/samples.rs"]
mod samples;

#[test]
#[ignore = "requires task model:siglip2 and the 50 description benchmark images"]
fn real_siglip2_default_find_matches_study() {
    let root = tempfile::tempdir().unwrap();
    let originals = root.path().join("images");
    fs::create_dir(&originals).unwrap();
    let mut labels = HashMap::new();
    for (i, (name, label, digest, _)) in samples::SAMPLES.iter().enumerate() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/description-images")
            .join(name);
        let bytes = fs::read(&source).unwrap();
        assert_eq!(icatalog_engine::previews::hash(&bytes), *digest);
        let filename = format!("{i:02}.{}", source.extension().unwrap().to_str().unwrap());
        fs::write(originals.join(&filename), bytes).unwrap();
        labels.insert(filename, *label);
    }
    let path = root.path().join("study.icatalog");
    let mut ctx = Context::open(&path).unwrap();
    dispatch_guarded(&mut ctx, "init", &Params::new()).unwrap();
    dispatch_guarded(
        &mut ctx,
        "import",
        Params::new().set("path", originals.to_str().unwrap()),
    )
    .unwrap();
    dispatch_guarded(
        &mut ctx,
        "previews",
        Params::new().set("action", "generate"),
    )
    .unwrap();
    fs::remove_dir_all(originals).unwrap();
    let before = ctx.catalog().generation().unwrap();
    for expected in ["Indexed 50, cached 0", "Indexed 0, cached 50"] {
        let out =
            dispatch_guarded(&mut ctx, "semantic", Params::new().set("action", "index")).unwrap();
        assert!(out.render().contains(expected), "{}", out.render());
    }
    drop(ctx);
    let mut ctx = Context::open_read_only(&path).unwrap();
    assert_eq!(
        ctx.catalog().generation().unwrap(),
        Some(before.unwrap() + 50)
    );
    let study = include_str!("../../../docs/siglip2-results.tsv");
    let mut checked = 0;
    let mut retained = 0;
    let mut rejected = 0;
    for line in study.lines().skip(1) {
        let cols: Vec<_> = line.split('\t').collect();
        let q = cols[1];
        let Outcome::Table { rows, .. } = dispatch_guarded(
            &mut ctx,
            "find",
            Params::new()
                .set("query", q)
                .set("limit", "5")
                .set("min-similarity", "-1"),
        )
        .unwrap() else {
            panic!("expected table")
        };
        let ranked: Vec<_> = rows.iter().map(|row| labels[&row[1]]).collect();
        assert_eq!(ranked.len(), 5);
        // The independent benchmark used a different JPEG decoder revision.
        // Track distractor changes separately from intended image ranks.
        if ranked[..3] != [cols[5], cols[7], cols[8]] {
            eprintln!(
                "{q}: top three {:?}, study {:?}",
                &ranked[..3],
                [cols[5], cols[7], cols[8]]
            );
        }
        let Outcome::Table { rows, .. } = dispatch_guarded(
            &mut ctx,
            "find",
            Params::new().set("query", q).set("show-scores", "true"),
        )
        .unwrap() else {
            panic!("expected table")
        };
        let visual: Vec<_> = rows
            .iter()
            .filter(|r| r[4].starts_with("SigLIP 2"))
            .collect();
        assert!(visual.len() <= 20);
        for row in &visual {
            assert!(row[5].parse::<f32>().unwrap() >= icatalog_engine::DEFAULT_SIMILARITY);
            assert_eq!(row[6], "0.075");
        }
        if cols[0] != "control" {
            let rank = ranked
                .iter()
                .position(|label| *label == cols[2])
                .map(|i| i + 1);
            assert_eq!(rank, Some(cols[3].parse().unwrap()), "{q}");
            let filtered_rank = visual
                .iter()
                .position(|r| labels[&r[1]] == cols[2])
                .map(|i| i + 1);
            if filtered_rank.is_some() {
                retained += 1;
                assert_eq!(filtered_rank, rank, "{q}");
            } else {
                eprintln!("Filtered target for {q}");
            }
        } else if visual.is_empty() {
            rejected += 1;
        } else {
            eprintln!("Unexpected absent-subject hit for {q}");
        }
        checked += 1;
    }
    assert_eq!(checked, 120);
    eprintln!(
        "Balanced kept {retained}/110 intended targets and rejected {rejected}/10 absent subjects"
    );
    assert_eq!((retained, rejected), (108, 10));
    // Additional probes outside the threshold calibration set. Require
    // multiple known matches for broad categories and log unexpected ones.
    for query in [
        "birds",
        "musical instruments",
        "wild animals",
        "kangaroo",
        "toaster",
        "cheetah",
        "traffic light",
    ] {
        let Outcome::Table { rows, .. } = dispatch_guarded(
            &mut ctx,
            "find",
            Params::new().set("query", query).set("show-scores", "true"),
        )
        .unwrap() else {
            panic!("expected table")
        };
        let hits: Vec<_> = rows
            .iter()
            .filter(|r| r[4].starts_with("SigLIP 2"))
            .map(|r| (labels[&r[1]], &r[5]))
            .collect();
        eprintln!("{query} {hits:?}");
        let expected: &[&str] = match query {
            "birds" => &["flamingo", "eagle", "owl"],
            "musical instruments" => &["violin", "guitar", "piano"],
            "wild animals" => &["zebra", "giraffe", "elephant"],
            "toaster" | "cheetah" => {
                assert!(hits.is_empty(), "{query}");
                &[]
            }
            _ => &[],
        };
        for label in expected {
            assert!(hits.iter().any(|(hit, _)| hit == label), "{query}: {label}");
        }
    }
    let empty = dispatch_guarded(
        &mut ctx,
        "semantic",
        Params::new()
            .set("action", "search")
            .set("query", "cat")
            .set("min-similarity", "1")
            .set("show-scores", "true"),
    )
    .unwrap();
    assert_eq!(empty.render().lines().count(), 1);
    let Outcome::Semantic(matches) = empty else {
        panic!("expected reusable scores")
    };
    let mut q = icatalog_catalog::AssetQuery::default();
    let hits = matches
        .apply_at(ctx.catalog(), &mut q, icatalog_engine::DEFAULT_SIMILARITY)
        .unwrap();
    assert!(!hits.is_empty());
    for option in ["text-only", "description-only"] {
        let Outcome::Table { rows, .. } = dispatch_guarded(
            &mut ctx,
            "find",
            Params::new()
                .set("query", "pet with whiskers")
                .set(option, "true"),
        )
        .unwrap() else {
            panic!("expected table")
        };
        assert!(rows.is_empty());
    }
}
