# Shared by the upload and publication checks.
release_package_names() {
  local version=$1
  printf '%s\n' \
    "icatalog-$version-windows-x64.zip" \
    "icatalog-$version-windows-x64.msi" \
    "icatalog-$version-windows-arm64.zip" \
    "icatalog-$version-windows-arm64.msi" \
    "icatalog-$version-macos-arm64.tar.gz" \
    "icatalog-$version-linux-amd64.deb" \
    "icatalog-$version-linux-x86_64.rpm" \
    "icatalog-$version-linux-x86_64.pkg.tar.zst" \
    "icatalog-$version-x86_64-unknown-linux-musl.tar.gz" \
    "icatalog-$version-aarch64-unknown-linux-musl.tar.gz"
}
