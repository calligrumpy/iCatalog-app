#!/usr/bin/env bash
# Upload only after all matrix jobs pass. Publication remains a separate step.
set -euo pipefail

tag=${1:?release tag required}
recovery=${2:?recovery flag required}
directory=${3:?asset directory required}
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
version=${tag#v}
expected=(
  "icatalog-$version-windows-x64.zip"
  "icatalog-$version-windows-x64.msi"
  "icatalog-$version-windows-arm64.zip"
  "icatalog-$version-windows-arm64.msi"
  "icatalog-$version-macos-arm64.tar.gz"
  "icatalog-$version-linux-amd64.deb"
  "icatalog-$version-linux-x86_64.rpm"
  "icatalog-$version-linux-x86_64.pkg.tar.zst"
  "icatalog-$version-x86_64-unknown-linux-musl.tar.gz"
  "icatalog-$version-aarch64-unknown-linux-musl.tar.gz"
)
test "$(find . -maxdepth 1 -type f | wc -l | tr -d ' ')" -eq "${#expected[@]}"
for asset in "${expected[@]}"; do
  test -s "$asset" || { echo "Missing release asset: $asset" >&2; exit 1; }
done
sha256sum -- * > SHA256SUMS
if [[ "$recovery" == true ]]; then
  gh release upload "$tag" --clobber -- *
else
  gh release upload "$tag" -- *
fi
