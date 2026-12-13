#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/release-package-names.sh"
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
export FIXTURES="$scratch"
tag=v1.0.0-alpha.1

cat > "$scratch/gh" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
case "$2" in
  'repos/{owner}/{repo}/git/ref/tags/v1.0.0-alpha.1')
    echo refs/tags/v1.0.0-alpha.1 ;;
  --paginate)
    case "$3" in
      'repos/{owner}/{repo}/releases?per_page=100') cat "$FIXTURES/releases" ;;
      'repos/{owner}/{repo}/releases/42/assets?per_page=100') cat "$FIXTURES/assets" ;;
      *) exit 1 ;;
    esac ;;
  -H)
    [[ "$3" == 'Accept: application/octet-stream' && "$4" == 'repos/{owner}/{repo}/releases/assets/99' ]]
    cat "$FIXTURES/SHA256SUMS" ;;
  --method)
    [[ "$3" == PATCH && "$4" == 'repos/{owner}/{repo}/releases/42' && "$5" == -F && "$6" == draft=false ]]
    touch "$FIXTURES/patched"
    echo https://example.invalid/releases/tag/v1.0.0-alpha.1 ;;
  'repos/{owner}/{repo}/releases/tags/v1.0.0-alpha.1')
    test -f "$FIXTURES/patched"
    printf '42\tfalse\n' ;;
  *) exit 1 ;;
esac
EOF
chmod +x "$scratch/gh"
export PATH="$scratch:$PATH"

printf '42\t%s\ttrue\ttrue\n' "$tag" > "$scratch/releases"
digest=$(printf '%064d' 0)
while IFS= read -r name; do
  printf '%s\t1\tuploaded\t10\tsha256:%s\n' "$name" "$digest"
  printf '%s  %s\n' "$digest" "$name" >> "$scratch/SHA256SUMS"
done < <(release_package_names "${tag#v}") > "$scratch/packages"
# shasum is available on macOS and sha256sum is available in CI.
if command -v sha256sum >/dev/null; then
  checksum=$(sha256sum "$scratch/SHA256SUMS")
else
  checksum=$(shasum -a 256 "$scratch/SHA256SUMS")
fi
printf 'SHA256SUMS\t99\tuploaded\t1000\tsha256:%s\n' "${checksum%% *}" > "$scratch/assets"

reject() {
  if bash packaging/publish-release.sh "$tag" > "$scratch/result" 2>&1; then
    echo "Publication accepted: $1" >&2
    exit 1
  fi
  grep -Fq "$2" "$scratch/result"
  test ! -e "$scratch/patched"
}
reject 'missing packages' 'must contain all ten packages'
grep -v 'windows-arm64.msi' "$scratch/packages" >> "$scratch/assets"
reject 'one missing MSI' 'must contain all ten packages'
grep 'windows-arm64.msi' "$scratch/packages" >> "$scratch/assets"

printf '43\t%s\tfalse\ttrue\n' "$tag" >> "$scratch/releases"
reject 'a draft and a public release for one tag' 'Multiple releases use'
printf '42\t%s\ttrue\tfalse\n' "$tag" > "$scratch/releases"
reject 'alpha draft marked as stable' 'release channel does not match'
printf '42\t%s\ttrue\ttrue\n' "$tag" > "$scratch/releases"

sed "s/$digest/$(printf '%064d' 1)/" "$scratch/assets" > "$scratch/wrong-digest"
mv "$scratch/assets" "$scratch/complete"
cp "$scratch/wrong-digest" "$scratch/assets"
reject 'package digest differs from manifest' 'Package digests do not match'
mv "$scratch/complete" "$scratch/assets"

bash packaging/publish-release.sh "$tag" --check
test ! -e "$scratch/patched"
bash packaging/publish-release.sh "$tag"
test -f "$scratch/patched"
