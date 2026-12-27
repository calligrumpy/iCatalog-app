mod collection;
mod describe;
mod edit;
mod find;
mod folders;
mod import;
mod init;
mod list;
pub(crate) mod media_operation;
mod media_root;
mod open;
mod original;
mod preview;
mod preview_smart;
mod previews;
mod refresh;
mod scan;
pub(crate) mod semantic;
mod smart_collection;
mod source;
mod status;
mod update;

use crate::{Command, Context, EngineError, Result};
use icatalog_catalog::APP_NAME;

pub(crate) static ALL: &[&dyn Command] = &[
    &init::Init,
    &open::Open,
    &original::Original,
    &list::List,
    &find::Find,
    &status::Status,
    &import::Import,
    &update::Update,
    &refresh::Refresh,
    &edit::Edit,
    &collection::Collection,
    &source::ManageSource,
    &media_operation::ManageFolders,
    &previews::Previews,
    &preview::Preview,
    &describe::Describe,
    &semantic::Semantic,
];

/// Return the catalogue row, or an error if the file is not initialised.
fn require_catalogue(ctx: &Context) -> Result<icatalog_catalog::CatalogueRow> {
    ctx.catalog().catalogue()?.ok_or_else(|| {
        EngineError::Unsupported(format!("not an {APP_NAME} catalogue (run `init` first)"))
    })
}

fn is_initialised(ctx: &Context) -> bool {
    matches!(ctx.catalog().catalogue(), Ok(Some(_)))
}

fn asset_table(assets: Vec<icatalog_catalog::Asset>) -> crate::Outcome {
    asset_table_with(assets, &[], |_| Vec::new())
}

fn asset_table_with(
    assets: Vec<icatalog_catalog::Asset>,
    extra_columns: &[&str],
    details: impl Fn(&icatalog_catalog::Asset) -> Vec<String>,
) -> crate::Outcome {
    let mut columns = vec!["id".into(), "name".into(), "path".into(), "format".into()];
    columns.extend(extra_columns.iter().map(|s| (*s).to_owned()));
    let rows = assets
        .into_iter()
        .map(|a| {
            let extra = details(&a);
            let mut row = vec![
                a.id.to_string(),
                a.name,
                a.path,
                a.format.unwrap_or_default(),
            ];
            row.extend(extra);
            row
        })
        .collect();
    crate::Outcome::table(columns, rows)
}
