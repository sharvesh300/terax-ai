#!/usr/bin/env bash
# Builds Terax from this checkout and installs it as an app on this Mac.
#
#   scripts/install-macos.sh            build, install to /Applications, relaunch
#   scripts/install-macos.sh --no-launch
#   scripts/install-macos.sh --dest ~/Applications
#
# Builds only the .app bundle (no DMG), without the updater artifacts that
# need the release signing key, and signs it ad hoc. Rebuilds are incremental:
# only what changed since the last run is compiled again.
set -euo pipefail

DEST="/Applications"
LAUNCH=1
APP_ID="app.crynta.terax"
APP_NAME="Terax.app"

usage() {
  sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dest)
      DEST="${2:?--dest needs a folder}"
      shift 2
      ;;
    --no-launch)
      LAUNCH=0
      shift
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

step() { printf '\n\033[1m==> %s\033[0m\n' "$*"; }
die() {
  printf '\033[31merror:\033[0m %s\n' "$*" >&2
  exit 1
}

[[ "$(uname -s)" == "Darwin" ]] || die "This script installs the macOS app; run it on a Mac."

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# --- Toolchain -------------------------------------------------------------

export PATH="$HOME/.cargo/bin:$PATH"
command -v cargo >/dev/null || die "Rust is not installed (https://rustup.rs)."
command -v node >/dev/null || die "Node.js 22 or newer is not installed."
xcrun --find clang >/dev/null 2>&1 ||
  die "Xcode Command Line Tools are missing: run xcode-select --install"

node_major="$(node -p 'process.versions.node.split(".")[0]')"
((node_major >= 22)) || die "Node.js 22 or newer is required (found $(node -v))."

# Tauri's build step runs `pnpm`. Without a global pnpm, run the exact version
# the project pins through npx.
if ! command -v pnpm >/dev/null; then
  pnpm_version="$(node -p 'require("./package.json").packageManager.split("@")[1].split("+")[0]')"
  shim_dir="$(mktemp -d)"
  trap 'rm -rf "$shim_dir"' EXIT
  cat >"$shim_dir/pnpm" <<EOF
#!/usr/bin/env bash
exec npx -y "pnpm@$pnpm_version" "\$@"
EOF
  chmod +x "$shim_dir/pnpm"
  export PATH="$shim_dir:$PATH"
  echo "Using pnpm $pnpm_version through npx (no global pnpm found)."
fi

# --- Dependencies ----------------------------------------------------------

if [[ ! -f node_modules/.modules.yaml || pnpm-lock.yaml -nt node_modules/.modules.yaml ]]; then
  step "Installing JavaScript dependencies"
  pnpm install --frozen-lockfile
fi

# --- Build -----------------------------------------------------------------

step "Building Terax (release)"
# createUpdaterArtifacts needs the upstream release key; this is a local
# build, so it is turned off. "-" signs ad hoc, which is all a Mac needs to
# run an app built on that same Mac.
# The repo pins tauri-plugin-notification 2.8 in Rust and 2.7 in npm; the
# CLI refuses that by default, though the two work together.
pnpm tauri build --bundles app --ignore-version-mismatches --config \
  '{"bundle":{"createUpdaterArtifacts":false,"macOS":{"signingIdentity":"-"}}}'

BUILT="$ROOT/src-tauri/target/release/bundle/macos/$APP_NAME"
[[ -d "$BUILT" ]] || die "Build finished but $BUILT is missing."

# --- Install ---------------------------------------------------------------

mkdir -p "$DEST" 2>/dev/null || true
[[ -w "$DEST" ]] || die "$DEST is not writable; try: $0 --dest ~/Applications"

TARGET="$DEST/$APP_NAME"
running() { pgrep -f "/$APP_NAME/Contents/MacOS/terax" >/dev/null 2>&1; }

# Quitting Terax from one of its own terminals would kill this script with
# it, so then the new build is installed beside the running one and takes
# over at the next launch.
inside_terax=0
[[ -n "${TERAX_PANE_ID:-}" ]] && inside_terax=1

if ((!inside_terax)) && running; then
  step "Quitting the running Terax"
  osascript -e "tell application id \"$APP_ID\" to quit" >/dev/null 2>&1 || true
  for _ in $(seq 1 50); do
    running || break
    sleep 0.2
  done
  if running; then
    echo "Terax did not quit (unsaved changes?). Close it and run this again." >&2
    exit 1
  fi
fi

step "Installing to $TARGET"
STAGING="$DEST/.$APP_NAME.installing"
PREVIOUS="$DEST/.$APP_NAME.previous"
rm -rf "$STAGING" "$PREVIOUS"
ditto "$BUILT" "$STAGING"
xattr -dr com.apple.quarantine "$STAGING" 2>/dev/null || true
# Swap in one rename, so a failure never leaves a half-copied app.
[[ -e "$TARGET" ]] && mv "$TARGET" "$PREVIOUS"
mv "$STAGING" "$TARGET"
rm -rf "$PREVIOUS"

codesign --verify --deep --strict "$TARGET" 2>/dev/null ||
  echo "warning: the installed app's signature did not verify." >&2

version="$(defaults read "$TARGET/Contents/Info.plist" CFBundleShortVersionString 2>/dev/null || echo "?")"
commit="$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo "?")"
dirty=""
[[ -n "$(git -C "$ROOT" status --porcelain --untracked-files=no 2>/dev/null)" ]] && dirty=" + uncommitted changes"
echo "Installed Terax $version from $commit$dirty."

if ((inside_terax)); then
  echo "You ran this from inside Terax: quit and reopen Terax to use the new build."
elif ((LAUNCH)); then
  open "$TARGET"
fi
