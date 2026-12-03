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
test "$(find . -maxdepth 1 -type f | wc -l | tr -d ' ')" -eq 8
sha256sum -- * > SHA256SUMS
if [[ "$recovery" == true ]]; then
  gh release upload "$tag" --clobber -- *
else
  gh release upload "$tag" -- *
fi
