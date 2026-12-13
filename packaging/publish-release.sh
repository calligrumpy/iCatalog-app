#!/usr/bin/env bash
# Publish an existing, complete release draft by its GitHub release ID.
set -euo pipefail
source "$(dirname "$0")/release-package-names.sh"

fail() {
  echo "$*" >&2
  exit 1
}

tag=${1:-}
mode=${2:-}
if [[ ! "$tag" =~ ^v?[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ||
      ( -n "$mode" && "$mode" != --check ) || $# -gt 2 ]]; then
  fail 'Usage: task release:publish -- <tag> [--check]'
fi

releases='repos/{owner}/{repo}/releases'
matches=$(gh api --paginate "$releases?per_page=100" \
  --jq '.[] | [.id,.tag_name,.draft,.prerelease] | @tsv' |
  awk -F '\t' -v tag="$tag" '$2 == tag')
[[ -n "$matches" ]] || fail "No release draft found for $tag."
[[ "$matches" != *$'\n'* ]] || fail "Multiple releases use $tag. Resolve the duplicate entries before publishing."
IFS=$'\t' read -r release_id release_tag draft prerelease <<< "$matches"
[[ "$release_id" =~ ^[0-9]+$ && "$release_tag" == "$tag" && "$draft" == true ]] ||
  fail "The release for $tag must be a draft."

expected_prerelease=false
if [[ "$tag" == *-* ]]; then
  expected_prerelease=true
fi
[[ "$prerelease" == "$expected_prerelease" ]] || fail "The release channel does not match $tag."
ref=$(gh api "repos/{owner}/{repo}/git/ref/tags/$tag" --jq .ref)
[[ "$ref" == "refs/tags/$tag" ]] || fail "The Git tag $tag must exist before publication."

release="$releases/$release_id"
assets=$(gh api --paginate "$release/assets?per_page=100" \
  --jq '.[] | [.name,.id,.state,.size,(.digest // "")] | @tsv')
expected_names=$({ release_package_names "${tag#v}"; printf '%s\n' SHA256SUMS; } | LC_ALL=C sort)
actual_names=$(printf '%s\n' "$assets" | cut -f1 | LC_ALL=C sort)
[[ "$actual_names" == "$expected_names" ]] ||
  fail "The draft for $tag must contain all ten packages and SHA256SUMS. Check the Release builds upload."

manifest_id=
manifest_digest=
package_checksums=()
while IFS=$'\t' read -r name asset_id state size digest; do
  [[ "$asset_id" =~ ^[0-9]+$ && "$state" == uploaded &&
     "$size" =~ ^[1-9][0-9]*$ && "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] ||
    fail "Asset $name is missing a completed upload or SHA-256 digest."
  if [[ "$name" == SHA256SUMS ]]; then
    manifest_id=$asset_id
    manifest_digest=${digest#sha256:}
  else
    package_checksums+=("${digest#sha256:}  $name")
  fi
done <<< "$assets"

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
gh api -H 'Accept: application/octet-stream' "repos/{owner}/{repo}/releases/assets/$manifest_id" > "$scratch/SHA256SUMS"
if command -v sha256sum >/dev/null; then
  checksum=$(sha256sum "$scratch/SHA256SUMS")
else
  checksum=$(shasum -a 256 "$scratch/SHA256SUMS")
fi
[[ "${checksum%% *}" == "$manifest_digest" ]] || fail 'SHA256SUMS does not match its GitHub digest.'
printf '%s\n' "${package_checksums[@]}" | LC_ALL=C sort > "$scratch/expected"
LC_ALL=C sort "$scratch/SHA256SUMS" > "$scratch/actual"
cmp -s "$scratch/expected" "$scratch/actual" || fail 'Package digests do not match SHA256SUMS.'

if [[ "$mode" == --check ]]; then
  echo "Draft $tag (release ID $release_id) has ten verified packages and SHA256SUMS."
  exit 0
fi

gh api --method PATCH "$release" -F draft=false --jq .html_url
published=$(gh api "$releases/tags/$tag" --jq '[.id,.draft] | @tsv')
[[ "$published" == "$release_id"$'\tfalse' ]] ||
  fail "GitHub did not resolve $tag to the verified release ID $release_id after publication."
