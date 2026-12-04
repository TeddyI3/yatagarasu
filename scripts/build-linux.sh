#!/usr/bin/env bash
# Linux packages signed for updates: AppImage, .deb and .rpm in dist/<version>/.
# Built from the current commit inside Ubuntu 22.04 (packaging/linux/Dockerfile).
# Signing key: ~/.tauri/yatagarasu-updater.key (or TAURI_KEY=path).
set -euo pipefail
cd "$(dirname "$0")/.."

key=${TAURI_KEY:-$HOME/.tauri/yatagarasu-updater.key}
[[ -f $key ]] || { echo "Signing key not found: $key" >&2; exit 1; }
if ! git diff --quiet HEAD; then
  echo "There are uncommitted changes: packages are built from the commit, commit first." >&2
  exit 1
fi

version=$(node -p "require('./package.json').version")
out=dist/$version
rm -rf "$out" && mkdir -p "$out"

docker build -t yatagarasu-build packaging/linux
git archive --format=tar HEAD | docker run --rm -i \
  -v "$key:/run/signing.key:ro" \
  -v yatagarasu-cargo:/root/.cargo/registry \
  -v yatagarasu-target:/target \
  -v "$PWD/$out:/out" \
  -e OWNER="$(id -u):$(id -g)" \
  yatagarasu-build bash -euo pipefail -c '
    tar -x -C /src
    export TAURI_SIGNING_PRIVATE_KEY="$(cat /run/signing.key)" TAURI_SIGNING_PRIVATE_KEY_PASSWORD=""
    rm -rf /target/release/bundle
    npm ci --no-audit --no-fund
    npm run tauri build
    b=/target/release/bundle
    cp "$b"/appimage/*.AppImage "$b"/appimage/*.AppImage.sig \
       "$b"/deb/*.deb "$b"/deb/*.deb.sig \
       "$b"/rpm/*.rpm "$b"/rpm/*.rpm.sig /out/
    chown -R "$OWNER" /out'

(cd "$out" && sha256sum -- *.AppImage *.deb *.rpm > SHA256SUMS)
echo "Packages in $out:"
ls -lh "$out"
