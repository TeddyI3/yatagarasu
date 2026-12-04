#!/usr/bin/env bash
# Linux packages signed for updates: AppImage, .deb and .rpm in dist/<version>/.
# Built from the current commit inside Ubuntu 22.04 (packaging/linux/Dockerfile).
# Signing key: ~/.tauri/yatagarasu-updater.key (or TAURI_KEY=path); its
# password is asked for, or read from TAURI_KEY_PASSWORD.
#
# Two separate containers, so that no dependency ever sees the key (AUD-020):
#  1. build: network, no key, fresh caches, npm lifecycle scripts skipped;
#  2. sign: no network and no project code, only the packages, the key and the
#     Tauri CLI pinned in the image. The signatures are then checked against
#     the public key in tauri.conf.json.
set -euo pipefail
cd "$(dirname "$0")/.."

key=${TAURI_KEY:-$HOME/.tauri/yatagarasu-updater.key}
[[ -f $key ]] || { echo "Signing key not found: $key" >&2; exit 1; }
if ! git diff --quiet HEAD; then
  echo "There are uncommitted changes: packages are built from the commit, commit first." >&2
  exit 1
fi
if [[ -z ${TAURI_KEY_PASSWORD+set} ]]; then
  read -rsp "Password of the signing key (empty if it has none): " TAURI_KEY_PASSWORD
  echo
fi

version=$(node -p "require('./package.json').version")
out=dist/$version
rm -rf "$out" && mkdir -p "$out"

lock() { node -p "require('./package-lock.json').packages['node_modules/$1'].$2"; }
docker build -t yatagarasu-build \
  --build-arg TAURI_CLI_VERSION="$(lock @tauri-apps/cli version)" \
  --build-arg TAURI_CLI_INTEGRITY="$(lock @tauri-apps/cli integrity)" \
  --build-arg TAURI_CLI_NATIVE_INTEGRITY="$(lock @tauri-apps/cli-linux-x64-gnu integrity)" \
  packaging/linux

# 1. build, without the key
git archive --format=tar HEAD | docker run --rm -i \
  -v "$PWD/$out:/out" \
  -e OWNER="$(id -u):$(id -g)" \
  yatagarasu-build bash -euo pipefail -c '
    tar -x -C /src
    npm ci --ignore-scripts --no-audit --no-fund
    node_modules/.bin/tauri build --config "{\"bundle\":{\"createUpdaterArtifacts\":false}}" -- --locked
    b=/target/release/bundle
    cp "$b"/appimage/*.AppImage "$b"/deb/*.deb "$b"/rpm/*.rpm /out/
    chown -R "$OWNER" /out'

# 2. sign, offline
export TAURI_SIGNING_PRIVATE_KEY_PASSWORD=$TAURI_KEY_PASSWORD
docker run --rm --network none --read-only --tmpfs /tmp \
  --cap-drop ALL --security-opt no-new-privileges \
  --user "$(id -u):$(id -g)" -e HOME=/tmp \
  -e TAURI_SIGNING_PRIVATE_KEY_PASSWORD \
  -v "$key:/run/signing.key:ro" \
  -v "$PWD/$out:/out" \
  yatagarasu-build bash -euo pipefail -c '
    for f in /out/*.AppImage /out/*.deb /out/*.rpm; do
      tauri signer sign -f /run/signing.key "$f" > /dev/null
    done'
unset TAURI_SIGNING_PRIVATE_KEY_PASSWORD TAURI_KEY_PASSWORD

node scripts/verify-signatures.mjs "$out"/*.AppImage "$out"/*.deb "$out"/*.rpm
(cd "$out" && sha256sum -- *.AppImage *.deb *.rpm > SHA256SUMS)
echo "Packages in $out:"
ls -lh "$out"
