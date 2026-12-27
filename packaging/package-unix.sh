#!/usr/bin/env bash
# Package already-built binaries; no compilation or downloads happen here.
set -euo pipefail

target=${1:-}
case "$target" in
  aarch64-apple-darwin|x86_64-unknown-linux-gnu|x86_64-unknown-linux-musl|aarch64-unknown-linux-musl) ;;
  *) echo 'Usage: package-unix.sh aarch64-apple-darwin|x86_64-unknown-linux-gnu|x86_64-unknown-linux-musl|aarch64-unknown-linux-musl' >&2; exit 1 ;;
esac
version=$(bash packaging/version.sh)
binary_dir=${ICATALOG_RELEASE_BINARY_DIR:-target/$target/release}
output_dir=${ICATALOG_RELEASE_OUTPUT_DIR:-target/release-assets}
binaries=(icatalog icatalog-ui)
build_hint="task release:build -- --target $target"
if [[ "$target" == *-linux-musl ]]; then
  binaries=(icatalog)
  build_hint="task nas:build -- $target"
fi
for binary in "${binaries[@]}"; do
  if [[ ! -x "$binary_dir/$binary" ]]; then
    echo "Missing executable $binary_dir/$binary; run $build_hint first." >&2
    exit 1
  fi
done
mkdir -p "$output_dir" target
stage=$(mktemp -d target/release-stage.XXXXXX)
trap 'rm -rf "$stage"' EXIT

# Verify the exact staged executable before signing or packaging. Recovery
# builds from older tags may predate the helper or its executable checksum.
check_artwork() {
  local ui=$1 artwork=$2 sum
  if [[ -f crates/icatalog-media/examples/desktop_icons/main.rs ]]; then
    if command -v sha256sum >/dev/null; then
      sum=$(sha256sum < "$ui")
    else
      sum=$(shasum -a 256 < "$ui")
    fi
    if ! cmp -s "$artwork" "$binary_dir/icons/app-icon.svg" ||
        ! printf 'sha256:%s' "${sum%% *}" | cmp -s - "$binary_dir/icons/icatalog-ui.sha256"; then
      echo "Missing or stale desktop artwork or executable; run $build_hint first." >&2
      exit 1
    fi
  fi
}

if [[ "$target" == *-linux-musl ]]; then
  install -m 755 "$binary_dir/icatalog" "$stage/icatalog"
  bash packaging/copy-notices.sh "$stage/licenses"
  entries=(icatalog)
  if [[ -d "$stage/licenses" ]]; then entries+=(licenses); fi
  COPYFILE_DISABLE=1 tar -czf "$output_dir/icatalog-$version-$target.tar.gz" -C "$stage" "${entries[@]}"
elif [[ "$target" == aarch64-apple-darwin ]]; then
  bundle="$stage/iCatalog.app/Contents"
  mkdir -p "$bundle/MacOS" "$bundle/Resources"
  install -m 755 "$binary_dir/icatalog-ui" "$bundle/MacOS/icatalog-ui"
  icon_key=
  # Historical recovery builds can predate the desktop artwork helper.
  if [[ -f crates/icatalog-media/examples/desktop_icons/main.rs || -f crates/icatalog-media/examples/desktop_icons.rs ]]; then
    if ! cmp -s packaging/icons/app-icon.svg "$binary_dir/icons/app-icon.svg" ||
        [[ ! -s "$binary_dir/icons/icatalog.icns" ]]; then
      echo "Missing or stale macOS icon; run $build_hint first." >&2
      exit 1
    fi
    check_artwork "$bundle/MacOS/icatalog-ui" packaging/icons/app-icon.svg
    install -m 644 "$binary_dir/icons/icatalog.icns" "$bundle/Resources/"
    icon_key='<key>CFBundleIconFile</key><string>icatalog.icns</string>'
  fi
  install -m 755 "$binary_dir/icatalog" "$stage/icatalog"
  bash packaging/copy-notices.sh "$stage/licenses"
  bash packaging/copy-notices.sh "$bundle/Resources/licenses"
  cat > "$bundle/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>iCatalog</string>
  <key>CFBundleDisplayName</key><string>iCatalog</string>
  <key>CFBundleIdentifier</key><string>org.icatalog.desktop</string>
  <key>CFBundleExecutable</key><string>icatalog-ui</string>
  $icon_key
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version%%-*}</string>
  <key>CFBundleVersion</key><string>${version%%-*}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
$(bash packaging/macos-document-types.sh crates/icatalog-ui/Cargo.toml)
</dict></plist>
EOF
  plutil -lint "$bundle/Info.plist"
  # Ad-hoc signing supports Apple Silicon execution; this is not Developer ID signing.
  codesign --force --sign - "$stage/iCatalog.app"
  codesign --verify --strict "$stage/iCatalog.app"
  # Avoid AppleDouble sidecars appearing as extra sealed resources in other extractors.
  entries=(iCatalog.app icatalog)
  if [[ -d "$stage/licenses" ]]; then entries+=(licenses); fi
  COPYFILE_DISABLE=1 tar -czf "$output_dir/icatalog-$version-macos-arm64.tar.gz" -C "$stage" "${entries[@]}"
else
  install -d "$stage/usr/bin" "$stage/usr/share/applications" "$stage/usr/share/mime/packages"
  install -m 755 "$binary_dir/icatalog" "$binary_dir/icatalog-ui" "$stage/usr/bin/"
  install -m 644 packaging/icatalog.desktop "$stage/usr/share/applications/"
  icons="$stage/usr/share/icons/hicolor/scalable/apps"
  install -d "$icons"
  install -m 644 packaging/icons/app-icon.svg "$icons/icatalog.svg"
  check_artwork "$stage/usr/bin/icatalog-ui" "$icons/icatalog.svg"
  install -m 644 packaging/icatalog-mime.xml "$stage/usr/share/mime/packages/"
  bash packaging/copy-notices.sh "$stage/usr/share/licenses/icatalog"
  # Debian/RPM use ~ for prereleases; Arch forbids '-' in pkgver.
  package_version=$(printf '%s' "$version" | sed 's/-/~/')
  common=(-s dir -n icatalog --iteration 1
    --license MIT --description 'iCatalog media catalogue and command-line interface'
    --maintainer 'iCatalog contributors' -C "$stage")
  fpm "${common[@]}" -v "$package_version" -t deb -a amd64 --deb-no-default-config-files \
    --depends 'libc6 >= 2.35' --depends libgcc-s1 --depends libstdc++6 \
    --depends libxkbcommon0 --depends libwayland-client0 --depends libx11-6 \
    --depends libegl1 --depends libvulkan1 --depends xdg-desktop-portal \
    -p "$output_dir/icatalog-$version-linux-amd64.deb" usr
  fpm "${common[@]}" -v "$package_version" -t rpm -a x86_64 --rpm-auto-add-directories \
    --depends 'glibc >= 2.35' --depends libgcc --depends libstdc++ \
    --depends libxkbcommon --depends libwayland-client --depends libX11 \
    --depends libglvnd-egl --depends vulkan-loader --depends xdg-desktop-portal \
    -p "$output_dir/icatalog-$version-linux-x86_64.rpm" usr
  arch_package="$output_dir/icatalog-$version-linux-x86_64.pkg.tar.zst"
  fpm "${common[@]}" -v "${version//-/_}" -t pacman -a x86_64 --pacman-compression zstd \
    --depends 'glibc>=2.35' --depends gcc-libs --depends libxkbcommon \
    --depends wayland --depends libx11 --depends libglvnd \
    --depends vulkan-icd-loader --depends xdg-desktop-portal \
    -p "$arch_package" usr
  bash packaging/check-arch-package.sh "$arch_package"
fi
