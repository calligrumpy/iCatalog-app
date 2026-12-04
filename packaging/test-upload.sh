#!/usr/bin/env bash
set -euo pipefail
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
mkdir "$scratch/bin" "$scratch/assets"
cat > "$scratch/bin/gh" <<'EOF'
#!/usr/bin/env bash
if [[ "$2" == view ]]; then printf '%s\n' "$DRAFT"; else printf '%s\n' "$*" > "$CALL_LOG"; fi
EOF
chmod +x "$scratch/bin/gh"
version=1.0.0
for name in \
  "icatalog-$version-windows-x64.zip" "icatalog-$version-windows-x64.msi" \
  "icatalog-$version-windows-arm64.zip" "icatalog-$version-windows-arm64.msi" \
  "icatalog-$version-macos-arm64.tar.gz" "icatalog-$version-linux-amd64.deb" \
  "icatalog-$version-linux-x86_64.rpm" "icatalog-$version-linux-x86_64.pkg.tar.zst" \
  "icatalog-$version-x86_64-unknown-linux-musl.tar.gz" \
  "icatalog-$version-aarch64-unknown-linux-musl.tar.gz"; do
  printf fixture > "$scratch/assets/$name"
done
export PATH="$scratch/bin:$PATH" CALL_LOG="$scratch/call"
if DRAFT=false bash packaging/upload-release.sh "v$version" false "$scratch/assets"; then
  echo 'Published release accepted without recovery.' >&2; exit 1
fi
DRAFT=true bash packaging/upload-release.sh "v$version" false "$scratch/assets"
test -f "$scratch/assets/SHA256SUMS"
test -f "$scratch/call"
if grep -Fq -- --clobber "$scratch/call"; then echo 'Normal upload used clobber.' >&2; exit 1; fi
rm "$scratch/assets/SHA256SUMS" "$scratch/call" "$scratch/assets/icatalog-$version-windows-arm64.msi"
printf fixture > "$scratch/assets/unexpected.msi"
if DRAFT=true bash packaging/upload-release.sh "v$version" false "$scratch/assets"; then
  echo 'Wrong asset set accepted.' >&2; exit 1
fi
rm "$scratch/assets/unexpected.msi"
printf fixture > "$scratch/assets/icatalog-$version-windows-arm64.msi"
DRAFT=false bash packaging/upload-release.sh "v$version" true "$scratch/assets"
grep -Fq -- --clobber "$scratch/call"
