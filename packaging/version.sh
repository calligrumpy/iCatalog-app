#!/usr/bin/env bash
# Run from the repository root. Only the draft workflow opts into writing.
set -euo pipefail

version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' crates/icatalog-cli/Cargo.toml)
ui_version=$(sed -n 's/^version = "\([^"]*\)"$/\1/p' crates/icatalog-ui/Cargo.toml)
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ || "$version" != "$ui_version" ]]; then
  echo 'CLI and UI versions must match (X.Y.Z or X.Y.Z-prerelease, without build metadata).' >&2
  exit 1
fi
if [[ $# == 2 && "$1" == --set ]]; then
  next=${2#v}
  # Validate before writing any files. Match Cargo's canonical numbers and
  # the channels and bounds supported by packaging/windows/msi-version.ps1.
  number='(0|[1-9][0-9]{0,2})'
  pattern="^${number}\\.${number}\\.${number}(-(alpha|beta|rc)\\.([1-9][0-9]{0,2}))?$"
  if [[ ! "$next" =~ $pattern ]] ||
      (( BASH_REMATCH[1] > 255 || BASH_REMATCH[2] > 255 || BASH_REMATCH[3] > 64 || ${BASH_REMATCH[6]:-0} > 199 )); then
    echo 'Use X.Y.Z or X.Y.Z-{alpha,beta,rc}.N (X,Y <= 255, Z <= 64, N = 1..199), optionally prefixed with v.' >&2
    exit 1
  fi
  if [[ "$version" != "$next" ]]; then
    scratch=$(mktemp -d .release-version.XXXXXX)
    trap 'rm -rf "$scratch"' EXIT
    for crate in icatalog-cli icatalog-ui; do
      file="crates/$crate/Cargo.toml"
      sed "s/^version = \"[^\"]*\"$/version = \"$next\"/" "$file" > "$scratch/$crate"
      mv "$scratch/$crate" "$file"
    done
    cargo update -p icatalog-cli -p icatalog-ui
    # Reject unrelated dependency changes, even if Cargo chose to refresh them.
    sed -E '/^name = "icatalog-(cli|ui)"$/ { n
      s/^version = "[^"]*"$/version = "'"$next"'"/
    }' < <(git show HEAD:Cargo.lock) > "$scratch/expected"
    cmp "$scratch/expected" Cargo.lock || { echo 'Unexpected Cargo.lock changes.' >&2; exit 1; }
  fi
  bash packaging/version.sh "$2"
  exit
fi
if [[ $# -gt 0 && "${1#v}" != "$version" ]]; then
  echo "Release tag must be v$version or $version; update both Cargo manifests before tagging." >&2
  exit 1
fi
printf '%s\n' "$version"
