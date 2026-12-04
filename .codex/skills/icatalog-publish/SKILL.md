---
name: icatalog-publish
description: Prepare and publish an iCatalog alpha, beta, or stable GitHub release, including release checks and asset verification. Use when asked to publish or prepare an iCatalog release.
---

# Publish iCatalog

Read `AGENTS.md` and the release section of `docs/development.md`. Inspect the current workflow and repository state; do not assume historical CI or a local commit has reached GitHub. An explicit request to publish a specific release authorizes the necessary tag, push, draft and publication for that release. Preparing a release alone does not authorize publication. Preserve unrelated work, and never force-push or move a tag.

1. Establish the repository, target commit, version and release channel from the request and current state. Use `vX.Y.Z-alpha.N`, `vX.Y.Z-beta.N`, or `vX.Y.Z` for stable unless the user specifies another supported tag. Check existing tags/releases and ensure the release is not already published. If an essential choice is ambiguous, prepare what is possible and ask.
2. Update both binary Cargo versions and `Cargo.lock` if needed, document user-visible changes accurately, and run the relevant local gates including `task ci` and `task release:test`. Commit and push only changes belonging to this release; verify the intended commit and clean release inputs. Do not include unrelated work.
3. Prepare release notes from the changes since the relevant prior release, including migration/compatibility caveats and known signing/platform limits where relevant. Create the tag on the verified commit and a GitHub **draft** release, marking alpha/beta as prereleases and stable as a normal release. Verify tag, target and channel before dispatch.
4. Dispatch `Release builds` on the intended workflow revision with `release_tag` set to the tag and `recovery` false. The workflow builds tagged application code, overlays packaging and Taskfile from the dispatched revision, and uploads only after all desktop, Linux install and NAS jobs pass. Monitor the run. On failure, leave the release draft and diagnose; do not publish incomplete assets.
5. Verify the draft has the expected ten packages (including x64 and ARM64 Windows MSIs) and `SHA256SUMS`, download them and check every digest, names, versions, tag, notes and prerelease flag. Only after verification publish the draft. Confirm the published release and report its URL, commit, checks, and any limitations.

For recovery, inspect the existing release and CI before acting. The `recovery` input permits replacement of same-named assets and upload to an already published release. Do not select it without authorization for that specific recovery; it may replace public downloads. Do not delete releases or tags to retry. A direct request to publish does not authorize altering an existing published release.
