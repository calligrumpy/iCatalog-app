//! Local visual retrieval from the catalogue's saved image embeddings.
use super::{is_initialised, require_catalogue};
use crate::{Command, Context, EngineError, Outcome, ParamSpec, Params, Result};
use icatalog_catalog::{Asset, AssetQuery, Catalog};
use std::collections::HashMap;

#[cfg(any(test, all(feature = "descriptions", not(target_arch = "wasm32"))))]
mod index;

pub(super) struct Semantic;
const NEIGHBOURS: usize = 20;
pub const BROAD_SIMILARITY: f32 = 0.050;
pub const DEFAULT_SIMILARITY: f32 = 0.075;
pub const STRICT_SIMILARITY: f32 = 0.090;

pub(super) const MIN_SIMILARITY: ParamSpec = ParamSpec {
    name: "min-similarity",
    required: false,
    positional: false,
    doc: "minimum visual cosine score, inclusive (-1 to 1, default 0.075)",
};
pub(super) const SHOW_SCORES: ParamSpec = ParamSpec {
    name: "show-scores",
    required: false,
    positional: false,
    doc: "include all match sources, visual score and minimum in search results",
};

fn check_minimum(value: f32) -> Result<f32> {
    if (-1.0..=1.0).contains(&value) {
        Ok(value)
    } else {
        Err(EngineError::BadParam(
            "--min-similarity must be a finite number from -1 to 1".into(),
        ))
    }
}

pub(super) struct SearchOptions {
    pub minimum: f32,
    pub show_scores: bool,
}

impl SearchOptions {
    pub fn parse(params: &Params) -> Result<Self> {
        let minimum = match params.get(MIN_SIMILARITY.name) {
            Some(raw) => check_minimum(raw.parse().map_err(|_| {
                EngineError::BadParam("--min-similarity requires a number from -1 to 1".into())
            })?)?,
            None => DEFAULT_SIMILARITY,
        };
        let show_scores = match params.get(SHOW_SCORES.name) {
            None => false,
            Some("true") => true,
            Some(_) => return Err(EngineError::BadParam("expected --show-scores".into())),
        };
        Ok(Self {
            minimum,
            show_scores,
        })
    }

    pub fn table(
        &self,
        catalog: &Catalog,
        query: &AssetQuery,
        hits: &[(i64, f32)],
    ) -> Result<Outcome> {
        // An empty visual-only ranking without a text predicate would select every asset.
        let empty =
            query.text_like.is_none() && query.description_like.is_none() && hits.is_empty();
        let (assets, description_matches) = if empty {
            Default::default()
        } else if self.show_scores && query.text_like.is_some() {
            catalog.query_assets_with_description_matches(query)?
        } else {
            (catalog.query_assets(query)?, Default::default())
        };
        if !self.show_scores {
            return Ok(super::asset_table(assets));
        }
        Ok(super::asset_table_with(
            assets,
            &["match", "score", "minimum"],
            |asset| {
                let score = hits
                    .iter()
                    .find(|(id, _)| *id == asset.id)
                    .map(|(_, score)| *score);
                let hit = if let Some(text) = &query.text_like {
                    SearchMatch::combined(
                        asset,
                        text,
                        score,
                        description_matches.contains(&asset.id),
                    )
                } else {
                    SearchMatch {
                        score,
                        description: query.description_like.is_some(),
                        ..Default::default()
                    }
                };
                vec![
                    hit.sources().collect::<Vec<_>>().join(" + "),
                    score.map_or_else(|| "-".into(), |s| format!("{s:.6}")),
                    if score.is_some() {
                        self.minimum.to_string()
                    } else {
                        "-".into()
                    },
                ]
            },
        ))
    }
}

/// Independent sources for one result in the submitted search.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SearchMatch {
    /// Present only for a visual hit retained in the current scope and ranking.
    pub score: Option<f32>,
    filename: bool,
    path: bool,
    description: bool,
}

impl SearchMatch {
    /// Use the page's score and description match, and the same Unicode
    /// folding as the catalogue's icatalog_contains_ci for literal matches.
    pub fn combined(asset: &Asset, query: &str, score: Option<f32>, description: bool) -> Self {
        use caseless::default_case_fold_str;
        let needle = default_case_fold_str(query);
        let name = default_case_fold_str(&asset.name);
        let path = default_case_fold_str(&asset.path);
        let filename = name.contains(&needle);
        // Avoid counting a filename twice. Keep full-path queries spanning a separator.
        let path = if filename {
            path.strip_suffix(&name).unwrap_or(&path).contains(&needle) && !needle.is_empty()
        } else {
            path.contains(&needle)
        };
        Self {
            score,
            filename,
            path,
            description,
        }
    }

    /// Stable display order shared by Details and CLI diagnostics.
    pub fn sources(&self) -> impl Iterator<Item = &'static str> {
        [
            self.score.is_some().then_some("SigLIP 2"),
            self.filename.then_some("Filename"),
            self.path.then_some("Path"),
            self.description.then_some("Generated description"),
        ]
        .into_iter()
        .flatten()
    }
}

/// Scores belong to checksummed embeddings, including asset identity. Keep the
/// exact f32 bits so worker results can be compared without rounding scores.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SemanticMatches {
    catalogue: String,
    model: String,
    scores: HashMap<(i64, [u8; 32]), u32>,
    summary: String,
}

impl SemanticMatches {
    pub(crate) fn summary(&self) -> &str {
        &self.summary
    }

    /// Reapply scope and source/preview identity in the caller's page snapshot.
    /// A nonempty text filter keeps all literal hits after the nearest images.
    pub fn apply(&self, catalog: &Catalog, query: &mut AssetQuery) -> Result<()> {
        self.apply_at(catalog, query, DEFAULT_SIMILARITY)
            .map(|_| ())
    }

    /// Reuse the submitted query's unfiltered scores after a scope or minimum
    /// change. Return only visual hits in the same order as `query.ranked`.
    pub fn apply_at(
        &self,
        catalog: &Catalog,
        query: &mut AssetQuery,
        minimum: f32,
    ) -> Result<Vec<(i64, f32)>> {
        check_minimum(minimum)?;
        if catalog
            .catalogue()?
            .is_none_or(|row| row.id != self.catalogue)
        {
            return Err(EngineError::BadParam(
                "Catalogue changed. Search again.".into(),
            ));
        }
        query.ranked.clear();
        let mut scope = query.clone();
        scope.text_like = None;
        let mut top = Vec::with_capacity(NEIGHBOURS + 1);
        catalog.visit_embedding_keys(&scope, &self.model, |id, key| {
            if let Some(bits) = self.scores.get(&(id, *key)) {
                let score = f32::from_bits(*bits);
                if score < minimum {
                    return;
                }
                let pos = top.partition_point(|&(other, other_id)| {
                    other > score || (other == score && other_id < id)
                });
                if pos < NEIGHBOURS {
                    top.insert(pos, (score, id));
                    top.truncate(NEIGHBOURS);
                }
            }
        })?;
        query.ranked.extend(top.iter().map(|&(_, id)| id));
        Ok(top.into_iter().map(|(score, id)| (id, score)).collect())
    }
}

impl Command for Semantic {
    fn id(&self) -> &'static str {
        "semantic"
    }
    fn label(&self) -> &'static str {
        "Index or search images with SigLIP 2"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[
            MIN_SIMILARITY,
            SHOW_SCORES,
            ParamSpec {
                name: "action",
                required: true,
                positional: true,
                doc: "index current previews in the catalogue or search the saved index",
            },
            ParamSpec {
                name: "query",
                required: false,
                positional: false,
                doc: "text for search (up to 20 nearest images)",
            },
            ParamSpec {
                name: "catalogue-id",
                required: false,
                positional: false,
                doc: "expected catalogue identity",
            },
        ]
    }
    fn enabled(&self, ctx: &Context) -> bool {
        is_initialised(ctx)
    }
    fn run(&self, ctx: &mut Context, params: &Params) -> Result<Outcome> {
        let catalogue = require_catalogue(ctx)?.id;
        if params.get("catalogue-id").is_some_and(|id| id != catalogue) {
            return Err(EngineError::BadParam(
                "Catalogue changed. Reopen it first.".into(),
            ));
        }
        match (params.require("action")?, params.get("query")) {
            ("index", None) => {
                if params.get(MIN_SIMILARITY.name).is_some()
                    || params.get(SHOW_SCORES.name).is_some()
                {
                    return Err(EngineError::BadParam(
                        "--min-similarity and --show-scores require a search".into(),
                    ));
                }
                build(ctx, &catalogue)
            }
            ("search", Some(query)) if !query.trim().is_empty() => {
                let options = SearchOptions::parse(params)?;
                let mut matches = search(ctx, query)?;
                let tx = ctx
                    .catalog()
                    .connection()
                    .unchecked_transaction()
                    .map_err(icatalog_catalog::CatalogError::from)?;
                let mut q = AssetQuery::default();
                let hits = matches.apply_at(ctx.catalog(), &mut q, options.minimum)?;
                // Keep all scores in the outcome for later desktop sensitivity changes.
                matches.summary = options.table(ctx.catalog(), &q, &hits)?.render();
                tx.commit().map_err(icatalog_catalog::CatalogError::from)?;
                Ok(Outcome::Semantic(matches))
            }
            _ => Err(EngineError::BadParam(
                "Expected semantic <catalogue> index or search --query <text>.".into(),
            )),
        }
    }
}

fn missing_index() -> EngineError {
    EngineError::Unsupported("No current SigLIP 2 results. Run task model:siglip2, generate previews and use semantic <catalogue> index in a descriptions build.".into())
}

#[cfg(all(feature = "descriptions", not(target_arch = "wasm32")))]
mod native {
    use super::*;
    use icatalog_media::siglip2::{self, ImageEncoder, TextEncoder};
    use std::sync::{Mutex, PoisonError};

    pub fn semantic_available(ctx: &Context) -> bool {
        siglip2::text_installed()
            && ctx
                .catalog()
                .has_embeddings(siglip2::MODEL_ID)
                .unwrap_or(false)
    }
    pub(super) fn build(ctx: &mut Context, id: &str) -> Result<Outcome> {
        let mut encoder = None;
        let legacy = index::LegacyCache::new(&siglip2::directory(), siglip2::MODEL_ID, id);
        index::generate(ctx, id, &legacy, |jpeg| {
            let model = match &mut encoder {
                Some(model) => model,
                None => encoder.insert(ImageEncoder::load().map_err(model_error)?),
            };
            model.encode(jpeg).map_err(model_error)
        })
    }
    fn model_error(error: icatalog_media::MediaError) -> EngineError {
        EngineError::Unsupported(error.to_string())
    }
    pub(in crate::commands) fn search(ctx: &Context, query: &str) -> Result<SemanticMatches> {
        let id = require_catalogue(ctx)?.id;
        if !siglip2::text_installed() || !ctx.catalog().has_embeddings(siglip2::MODEL_ID)? {
            return Err(missing_index());
        }
        // Keep only the verified, pinned text encoder warm across desktop workers.
        static TEXT: Mutex<Option<TextEncoder>> = Mutex::new(None);
        let vector = {
            let mut guard = TEXT.lock().unwrap_or_else(PoisonError::into_inner);
            let model = match &mut *guard {
                Some(model) => model,
                None => guard.insert(TextEncoder::load().map_err(model_error)?),
            };
            model.encode(query).map_err(model_error)?
        };
        index::search(ctx, id, siglip2::MODEL_ID, &vector)
    }
}

#[cfg(not(all(feature = "descriptions", not(target_arch = "wasm32"))))]
mod native {
    use super::*;
    pub fn semantic_available(_: &Context) -> bool {
        false
    }
    pub(super) fn build(_: &mut Context, _: &str) -> Result<Outcome> {
        Err(missing_index())
    }
    pub(in crate::commands) fn search(_: &Context, _: &str) -> Result<SemanticMatches> {
        Err(missing_index())
    }
}

use native::build;
pub(super) use native::search;
pub use native::semantic_available;
