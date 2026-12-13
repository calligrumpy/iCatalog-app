#!/usr/bin/env bash
# Upload only after all matrix jobs pass. Publication remains a separate step.
set -euo pipefail

tag=${1:?release tag required}
recovery=${2:?recovery flag required}
directory=${3:?asset directory required}
source "$(dirname "$0")/release-package-names.sh"
if [[ "$recovery" != true && "$recovery" != false ]]; then
  echo 'Recovery flag must be true or false.' >&2
  exit 1
fi
draft=$(gh release view "$tag" --json isDraft --jq .isDraft)
if [[ "$draft" != true && "$recovery" != true ]]; then
  echo 'Release must be a draft unless recovery is explicitly selected.' >&2
  exit 1
fi
cd "$directory"
expected=()
while IFS= read -r asset; do
  expected+=("$asset")
done < <(release_package_names "${tag#v}")
test "$(find . -maxdepth 1 -type f | wc -l | tr -d ' ')" -eq "${#expected[@]}"
for asset in "${expected[@]}"; do
  test -s "$asset" || { echo "Missing release asset: $asset" >&2; exit 1; }
done
sha256sum -- "${expected[@]}" > SHA256SUMS
if [[ "$recovery" == true ]]; then
  gh release upload "$tag" --clobber -- "${expected[@]}" SHA256SUMS
else
  gh release upload "$tag" -- "${expected[@]}" SHA256SUMS
fi
