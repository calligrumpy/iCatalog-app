//! Explicit, bounded checks of published GitHub releases.
use icatalog_engine::{Command, Context, EngineError, Outcome, ParamSpec, Params};
use semver::Version;
use serde::Deserialize;
use std::io::Read;
use std::time::Duration;

// The repository ID survives GitHub renames and transfers without redirects.
const RELEASES: &str = "https://api.github.com/repositories/1437413477/releases?per_page=100";
/// The trusted release link shared by the command report and desktop About window.
pub const RELEASES_PAGE: &str = "https://github.com/calligrumpy/iCatalog-app/releases";
const MAX_RESPONSE: u64 = 1024 * 1024;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

fn report(current: &Version, releases: &[Release]) -> String {
    let newest = releases
        .iter()
        .filter(|r| !r.draft && (!current.pre.is_empty() || !r.prerelease))
        .filter_map(|r| Version::parse(r.tag_name.strip_prefix('v').unwrap_or(&r.tag_name)).ok())
        .filter(|v| !current.pre.is_empty() || v.pre.is_empty())
        .max();
    match newest {
        Some(version) if version > *current => format!("iCatalog {version} is available (installed: {current}).\n{RELEASES_PAGE}"),
        Some(_) => format!("Your version of iCatalog is up to date.\n{RELEASES_PAGE}"),
        None => format!("No suitable published iCatalog release was found (installed: {current}).\n{RELEASES_PAGE}"),
    }
}

pub(crate) struct CheckUpdates;
impl Command for CheckUpdates {
    fn id(&self) -> &'static str {
        "check-updates"
    }
    fn label(&self) -> &'static str {
        "Check for iCatalog updates"
    }
    fn params(&self) -> &'static [ParamSpec] {
        &[ParamSpec {
            name: "version",
            required: true,
            positional: false,
            doc: "installed iCatalog version",
        }]
    }
    fn run(&self, _ctx: &mut Context, params: &Params) -> icatalog_engine::Result<Outcome> {
        let current = Version::parse(params.require("version")?)
            .map_err(|_| EngineError::BadParam("invalid installed version".into()))?;
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(15))
            .redirects(0)
            .build();
        let response = agent
            .get(RELEASES)
            .set("User-Agent", "iCatalog-update-check")
            .set("Accept", "application/vnd.github+json")
            .call()
            .map_err(|e| EngineError::Unsupported(format!("could not check for updates: {e}")))?;
        if response.status() != 200 {
            return Err(EngineError::Unsupported(format!(
                "update server returned HTTP {}",
                response.status()
            )));
        }
        let mut bytes = Vec::new();
        response
            .into_reader()
            .take(MAX_RESPONSE + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_RESPONSE {
            return Err(EngineError::Unsupported(
                "update response is too large".into(),
            ));
        }
        let releases: Vec<Release> = serde_json::from_slice(&bytes).map_err(|error| {
            EngineError::Unsupported(format!("invalid update response: {error}"))
        })?;
        Ok(Outcome::Text(report(&current, &releases)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chooses_releases_by_semver_and_channel() {
        let releases: Vec<Release> = serde_json::from_str(r#"[{"tag_name":"v1.0.0-alpha.10","draft":false,"prerelease":true},{"tag_name":"v0.9.0","draft":false,"prerelease":false},{"tag_name":"v2.0.0","draft":true,"prerelease":false}]"#).unwrap();
        assert!(report(&Version::parse("1.0.0-alpha.2").unwrap(), &releases)
            .contains("1.0.0-alpha.10 is available"));
        assert_eq!(
            report(&Version::parse("0.9.0").unwrap(), &releases),
            "Your version of iCatalog is up to date.\nhttps://github.com/calligrumpy/iCatalog-app/releases"
        );
        assert!(report(&Version::parse("0.8.0").unwrap(), &releases).contains("0.9.0 is available"));
    }

    #[test]
    fn missing_or_invalid_version_fails_before_network_access() {
        let mut ctx = Context::open_in_memory().unwrap();
        assert!(CheckUpdates.run(&mut ctx, &Params::new()).is_err());
        let mut params = Params::new();
        params.set("version", "invalid");
        assert!(CheckUpdates.run(&mut ctx, &params).is_err());
    }
}
