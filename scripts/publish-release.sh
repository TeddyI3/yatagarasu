#!/usr/bin/env bash
# Publishes dist/<version>/ as a GitHub release of this repository, with
# latest.json, the file the app reads to check for updates.
# Notes: packaging/release-notes/<version>.md; the first paragraph is shown in the
# app's update notice. RELEASES_REPO=owner/name publishes to another repository.
set -euo pipefail
cd "$(dirname "$0")/.."

repo=${RELEASES_REPO:-TeddyI3/yatagarasu}
version=$(node -p "require('./package.json').version")
dir=dist/$version
notes=packaging/release-notes/$version.md
tag=v$version
[[ -f $notes ]] || { echo "Release notes missing: $notes" >&2; exit 1; }

appimage=$(ls "$dir"/*.AppImage) deb=$(ls "$dir"/*.deb) rpm=$(ls "$dir"/*.rpm)
# only packages signed with the key installed copies trust
node scripts/verify-signatures.mjs "$appimage" "$deb" "$rpm"
(cd "$dir" && sha256sum -c --quiet SHA256SUMS)
base="https://github.com/$repo/releases/download/$tag"

node - "$version" "$notes" "$base" "$appimage" "$deb" "$rpm" > "$dir/latest.json" <<'JS'
const fs = require("fs");
const path = require("path");
const [version, notesFile, base, appimage, deb, rpm] = process.argv.slice(2);
const summary = fs.readFileSync(notesFile, "utf8").split(/\n\s*\n/).map((p) => p.trim()).find((p) => p && !p.startsWith("#")) ?? "";
const entry = (file) => ({
  url: `${base}/${encodeURIComponent(path.basename(file))}`,
  signature: fs.readFileSync(`${file}.sig`, "utf8").trim(),
});
const platforms = {
  "linux-x86_64-appimage": entry(appimage),
  "linux-x86_64-deb": entry(deb),
  "linux-x86_64-rpm": entry(rpm),
};
platforms["linux-x86_64"] = platforms["linux-x86_64-appimage"];
console.log(JSON.stringify({ version, notes: summary, pub_date: new Date().toISOString(), platforms }, null, 2));
JS

if [[ ${1:-} == --dry-run ]]; then
  echo "Verified $dir/latest.json (no publication)"
  exit 0
fi
[[ $# == 0 ]] || exit 2
target=()
if [[ ${GITHUB_ACTIONS:-} == true ]]; then
  # Fail on existing tags, even when two publishers race.
  gh api --method POST "repos/$repo/git/refs" -f ref="refs/tags/$tag" -f sha="${GITHUB_SHA:?}"
  target=(--verify-tag)
fi
gh release create "$tag" "${target[@]}" --repo "$repo" --title "Yatagarasu $version" --notes-file "$notes" \
  "$appimage" "$deb" "$rpm" "$dir/latest.json" "$dir/SHA256SUMS"
echo "Published: https://github.com/$repo/releases/tag/$tag"
