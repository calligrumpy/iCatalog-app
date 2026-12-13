#!/usr/bin/env bash
# Install Task from its pinned upstream release on a GitHub-hosted runner.
set -euo pipefail

version=3.53.1
case "$RUNNER_OS/$RUNNER_ARCH" in
  Linux/X64)
    archive=task_linux_amd64.tar.gz
    sha256=a54a408f6861ff921f6e87774180db31bacd8c1e7c944ca696db9fea49a82fc7
    ;;
  Linux/ARM64)
    archive=task_linux_arm64.tar.gz
    sha256=e3ad19101493a0112e1f22ae8ccc54bf03e533b1076a0ca1e6c782a09ad2e588
    ;;
  macOS/ARM64)
    archive=task_darwin_arm64.tar.gz
    sha256=85d2d96c2380b33d7855b07b3f7a20dc7ca0eda999a26efa0fb5f6f32b366cd7
    ;;
  Windows/X64)
    archive=task_windows_amd64.zip
    sha256=27c0cd248c12cba03d8958d954a3df981c900be885ec9ce5f6a3cdc4e9a19316
    ;;
  Windows/ARM64)
    archive=task_windows_arm64.zip
    sha256=4f7c32c0b5a09aabfd860bcf4ff5649f0483339c1f7f90ad5ee55692da7237b6
    ;;
  *)
    echo "Unsupported Task runner: $RUNNER_OS/$RUNNER_ARCH" >&2
    exit 1
    ;;
esac

runner_temp=$RUNNER_TEMP
if [[ "$RUNNER_OS" == Windows ]]; then
  runner_temp=$(cygpath -u "$runner_temp")
fi
install_dir=$(mktemp -d "$runner_temp/icatalog-task.XXXXXX")
cd "$install_dir"
curl --fail --location --silent --show-error --retry 3 \
  --output "$archive" "https://github.com/go-task/task/releases/download/v$version/$archive"
if command -v sha256sum >/dev/null; then
  printf '%s  %s\n' "$sha256" "$archive" | sha256sum -c -
else
  printf '%s  %s\n' "$sha256" "$archive" | shasum -a 256 -c -
fi

if [[ "$RUNNER_OS" == Windows ]]; then
  export TASK_ARCHIVE_PATH
  TASK_ARCHIVE_PATH=$(cygpath -aw "$install_dir/$archive")
  pwsh -NoProfile -Command 'Expand-Archive -LiteralPath $env:TASK_ARCHIVE_PATH -DestinationPath .'
  ./task.exe --version
  cygpath -aw "$install_dir" >> "$GITHUB_PATH"
else
  tar -xzf "$archive" task
  ./task --version
  echo "$install_dir" >> "$GITHUB_PATH"
fi
