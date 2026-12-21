#!/usr/bin/env bash
# Yatagarasu installer for Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/TeddyI3/yatagarasu/master/install.sh | bash
#
# Picks the package that suits the distribution (.deb on Debian/Ubuntu and
# derivatives, .rpm on Fedora/RHEL/openSUSE, AppImage everywhere else), checks
# it against the release's SHA256SUMS, installs it and asks where to put
# shortcuts: application launcher, desktop, both or neither.
#
# Options:
#   --format deb|rpm|appimage          skip detection
#   --shortcuts launcher|desktop|both|none
#                                      skip the question (default without a terminal: launcher)
#   --from DIR                         use the packages and SHA256SUMS in DIR instead of downloading
#   --uninstall                        remove Yatagarasu and the shortcuts this script made
set -euo pipefail

repo=${YATAGARASU_REPO:-TeddyI3/yatagarasu}
data=${XDG_DATA_HOME:-$HOME/.local/share}
apps=$data/applications
entry=Yatagarasu.desktop
appimage_dir=$data/yatagarasu
# marks the files this script writes, so it never touches anything else
marker="X-Yatagarasu-Installer=true"

format="" shortcuts="" from="" uninstall=false

say() { printf '\033[1m==>\033[0m %s\n' "$*"; }
warn() { printf '\033[33mwarning:\033[0m %s\n' "$*" >&2; }
die() { printf '\033[31merror:\033[0m %s\n' "$*" >&2; exit 1; }
has() { command -v "$1" >/dev/null 2>&1; }

usage() {
  cat <<'EOF'
Yatagarasu installer for Linux

  --format deb|rpm|appimage                skip distribution detection
  --shortcuts launcher|desktop|both|none   skip the shortcut question
  --from DIR                               use the packages and SHA256SUMS in DIR
  --uninstall                              remove Yatagarasu and the shortcuts this script made
EOF
}

while (($#)); do
  case $1 in
    --format) format=${2:-}; shift 2 ;;
    --shortcuts) shortcuts=${2:-}; shift 2 ;;
    --from) from=${2:-}; shift 2 ;;
    --uninstall) uninstall=true; shift ;;
    -h | --help) usage; exit 0 ;;
    *) die "unknown option: $1 (see --help)" ;;
  esac
done

[[ $(uname -s) == Linux ]] || die "Yatagarasu is available only for Linux."
[[ $(uname -m) == x86_64 ]] || die "Yatagarasu is built only for x86_64, this computer is $(uname -m)."

if ((EUID == 0)); then
  sudo=()
  [[ $uninstall == true || $format == appimage ]] && warn "running as root: per-user files go to $HOME"
elif has sudo; then
  sudo=(sudo)
else
  sudo=(__no_sudo__)
fi
root() {
  [[ ${sudo[0]-} == __no_sudo__ ]] && die "administrator rights needed and sudo is missing: run as root, or use --format appimage"
  "${sudo[@]}" "$@"
}

# ---------- distribution ----------
# Prints the package manager to use, from ID and ID_LIKE in /etc/os-release.
package_manager() {
  local id="" like=""
  if [[ -r /etc/os-release ]]; then
    id=$(. /etc/os-release && echo "${ID:-}")
    like=$(. /etc/os-release && echo "${ID_LIKE:-}")
  fi
  for d in $id $like; do
    case $d in
      debian | ubuntu) has apt-get && { echo apt; return; } ;;
      fedora | rhel | centos) has dnf && { echo dnf; return; } ;;
      suse | opensuse*) has zypper && { echo zypper; return; } ;;
    esac
  done
  echo none
}

distro_name() {
  [[ -r /etc/os-release ]] && (. /etc/os-release && echo "${PRETTY_NAME:-${NAME:-unknown}}") || echo unknown
}

# ---------- questions ----------
# Reads from the terminal even when the script arrives through a pipe.
ask() {
  local prompt=$1 default=$2 answer=""
  if [[ -r /dev/tty ]] && { : </dev/tty; } 2>/dev/null; then
    read -r -p "$prompt" answer </dev/tty || true
  fi
  echo "${answer:-$default}"
}

choose_shortcuts() {
  [[ -n $shortcuts ]] && return
  echo
  echo "Where do you want a Yatagarasu shortcut?"
  echo "  1) Application launcher"
  echo "  2) Desktop"
  echo "  3) Both"
  echo "  4) Neither"
  case $(ask "Choice [1]: " 1) in
    1 | launcher) shortcuts=launcher ;;
    2 | desktop) shortcuts=desktop ;;
    3 | both) shortcuts=both ;;
    4 | none | neither) shortcuts=none ;;
    *) warn "unknown choice, using the application launcher"; shortcuts=launcher ;;
  esac
}

# ---------- download ----------
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
chmod 755 "$tmp" # apt reads the .deb as its own user

fetch() {
  local name=$1
  if [[ -n $from ]]; then
    cp "$from/$name" "$tmp/$name" || die "$name not found in $from"
  else
    curl -fL --progress-bar -o "$tmp/$name" "$release/$name" || die "download failed: $release/$name"
  fi
}

download() {
  local file=$1
  if [[ -n $from ]]; then
    release=""
  else
    has curl || die "curl is needed to download Yatagarasu."
    local version
    version=$(curl -fsSL "https://github.com/$repo/releases/latest/download/latest.json" |
      sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' | head -1)
    [[ -n $version ]] || die "could not read the latest version from github.com/$repo"
    release="https://github.com/$repo/releases/download/v$version"
    file=${file//@V@/$version}
  fi
  if [[ $file == *@V@* ]]; then # --from: the only package of that kind in DIR
    local pattern=${file//@V@/*} match
    match=$(cd "$from" && compgen -G "$pattern" | sort -V | tail -1) || true
    [[ -n $match ]] || die "no $pattern in $from"
    file=$match
  fi
  say "Downloading $file"
  fetch "$file"
  fetch SHA256SUMS
  (cd "$tmp" && grep -E "[ *]${file//./\\.}\$" SHA256SUMS | sha256sum -c --quiet -) ||
    die "$file does not match SHA256SUMS: not installed"
  pkg=$tmp/$file
}

# ---------- shortcuts ----------
# Launcher entry: the package's own (deb, rpm) or the one this script writes (AppImage).
# Hiding it uses the XDG rule: a file with the same name in ~/.local/share/applications wins.
source_entry() {
  if [[ $format == appimage ]]; then
    cat <<EOF
[Desktop Entry]
Type=Application
Name=Yatagarasu
Comment=Mail and calendar client with pluggable AI
Exec="$appimage_dir/Yatagarasu.AppImage" %U
Icon=yatagarasu
StartupWMClass=yatagarasu
Categories=Office;
Terminal=false
EOF
  else
    cat "/usr/share/applications/$entry"
  fi
}

ours() { [[ -f $1 ]] && grep -qx "$marker" "$1"; }

desktop_dir() {
  local d=""
  has xdg-user-dir && d=$(xdg-user-dir DESKTOP 2>/dev/null) || true
  [[ -n $d && $d != "$HOME" ]] || d=$HOME/Desktop
  echo "$d"
}

apply_shortcuts() {
  local launcher=false desktop=false
  case $shortcuts in
    launcher) launcher=true ;;
    desktop) desktop=true ;;
    both) launcher=true desktop=true ;;
    none) ;;
    *) die "--shortcuts must be launcher, desktop, both or none" ;;
  esac
  mkdir -p "$apps"
  local local_entry=$apps/$entry
  if [[ -f $local_entry ]] && ! ours "$local_entry"; then
    warn "$local_entry was not made by this installer: left as it is"
  elif [[ $format == appimage || $launcher == false ]]; then
    {
      source_entry
      [[ $launcher == false ]] && echo "NoDisplay=true"
      echo "$marker"
    } >"$local_entry"
  else
    rm -f "$local_entry" # the package's entry shows again
  fi
  has update-desktop-database && update-desktop-database "$apps" 2>/dev/null || true

  local dir file
  dir=$(desktop_dir)
  file=$dir/$entry
  if [[ $desktop == true ]]; then
    if [[ -f $file ]] && ! ours "$file"; then
      warn "$file already exists and was not made by this installer: left as it is"
    else
      mkdir -p "$dir"
      { source_entry; echo "$marker"; } >"$file"
      chmod +x "$file"
      # GNOME and derivatives launch desktop files only once marked as trusted
      has gio && gio set "$file" metadata::trusted true 2>/dev/null || true
    fi
  elif ours "$file"; then
    rm -f "$file"
  fi
  say "Shortcuts: $shortcuts"
}

# ---------- install ----------
install_package() {
  case $format in
    deb)
      download "Yatagarasu_@V@_amd64.deb"
      say "Installing with apt (administrator password needed)"
      root apt-get update -qq # stale or empty lists make the dependencies uninstallable
      root apt-get install -y "$pkg"
      ;;
    rpm)
      download "Yatagarasu-@V@-1.x86_64.rpm"
      if [[ $(package_manager) == zypper ]] || { ! has dnf && has zypper; }; then
        say "Installing with zypper (administrator password needed)"
        root zypper --non-interactive install --allow-unsigned-rpm "$pkg"
      else
        has dnf || die "neither dnf nor zypper found: use --format appimage"
        say "Installing with dnf (administrator password needed)"
        root dnf install -y "$pkg"
      fi
      ;;
    appimage)
      download "Yatagarasu_@V@_amd64.AppImage"
      say "Installing in $appimage_dir"
      install -Dm755 "$pkg" "$appimage_dir/Yatagarasu.AppImage"
      # icon from inside the AppImage (extracting needs no FUSE)
      chmod +x "$pkg"
      local icon=usr/share/icons/hicolor/128x128/apps/yatagarasu.png
      if (cd "$tmp" && "$pkg" --appimage-extract "$icon" >/dev/null 2>&1) && [[ -f $tmp/squashfs-root/$icon ]]; then
        install -Dm644 "$tmp/squashfs-root/$icon" "$data/icons/hicolor/128x128/apps/yatagarasu.png"
      else
        warn "could not extract the icon: shortcuts will show a generic one"
      fi
      if ! { has ldconfig && grep -q 'libfuse\.so\.2' <<<"$(ldconfig -p 2>/dev/null)"; }; then
        warn "FUSE 2 (libfuse.so.2) not found: the AppImage may not start until you install it (libfuse2, fuse2 or fuse-libs)."
      fi
      ;;
    *) die "--format must be deb, rpm or appimage" ;;
  esac
}

uninstall_all() {
  if has dpkg-query && [[ $(dpkg-query -W -f='${Status}' yatagarasu 2>/dev/null) == *" installed" ]]; then
    say "Removing the .deb package"
    root apt-get remove -y yatagarasu
  elif has rpm && rpm -q yatagarasu >/dev/null 2>&1; then
    say "Removing the .rpm package"
    if has dnf; then root dnf remove -y yatagarasu; else root zypper --non-interactive remove yatagarasu; fi
  fi
  if [[ -d $appimage_dir ]]; then
    say "Removing $appimage_dir"
    rm -rf "$appimage_dir"
    rm -f "$data/icons/hicolor/128x128/apps/yatagarasu.png"
  fi
  local f
  for f in "$apps/$entry" "$(desktop_dir)/$entry"; do
    ours "$f" && rm -f "$f"
  done
  say "Yatagarasu removed. Your settings and mail cache are kept."
}

if [[ $uninstall == true ]]; then
  uninstall_all
  exit 0
fi

if [[ -z $format ]]; then
  case $(package_manager) in
    apt) format=deb ;;
    dnf | zypper) format=rpm ;;
    *) format=appimage ;;
  esac
  say "Detected $(distro_name): installing the ${format/appimage/AppImage} package"
fi
choose_shortcuts
install_package
apply_shortcuts
say "Yatagarasu is installed. Updates arrive from within the app."
