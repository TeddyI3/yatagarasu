#!/usr/bin/env bash
# Sets or changes the password of the updater signing key (AUD-020). The key
# itself does not change, so installed copies keep accepting updates.
# A copy of the current key is kept next to it (.bak-<date>): move it offline.
# Key: ~/.tauri/yatagarasu-updater.key (or TAURI_KEY=path). Runs minisign in a
# container without network (packaging/linux/keytool.Dockerfile).
set -euo pipefail
cd "$(dirname "$0")/.."

key=${TAURI_KEY:-$HOME/.tauri/yatagarasu-updater.key}
[[ -f $key ]] || { echo "Signing key not found: $key" >&2; exit 1; }
backup="$key.bak-$(date +%Y%m%d-%H%M%S)"
cp -p -- "$key" "$backup"

docker build -q -t yatagarasu-keytool -f packaging/linux/keytool.Dockerfile packaging/linux > /dev/null
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# Tauri stores the minisign key file encoded in Base64
base64 -d -- "$key" > "$work/key"
echo "Current password: press Enter if the key has none."
docker run --rm -it --network none --cap-drop ALL --security-opt no-new-privileges \
  --user "$(id -u):$(id -g)" -v "$work:/k" yatagarasu-keytool minisign -C -s /k/key
base64 -w0 -- "$work/key" > "$work/key.b64"
install -m 600 -- "$work/key.b64" "$key"
echo "Password set. Previous key: $backup (move it offline, then delete it here)."
