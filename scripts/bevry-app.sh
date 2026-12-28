#!/bin/bash
# Build this fork as "Isocast (Bevry)", a standalone app bundle beside the
# upstream "/Applications/Isocast.app". It has its own bundle ids and its own
# support folder (baked in as the default support folder), so both apps can
# run at the same time without sharing state or sockets. The release script
# packages it ad-hoc, then this script re-signs the app, engine, CLI, and
# camera extension with the stable local Bevry Self-Signing identity when it
# is available, so macOS TCC permissions survive later rebuilds.
#
# Usage: scripts/bevry-app.sh
# Output: $ISOCAST_BEVRY_APP (default ~/Applications/Isocast (Bevry).app)
set -euo pipefail

cd "$(dirname "$0")/.."
root="$PWD"
version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\([^"]*\)"/\1/p' Cargo.toml)"
support="${ISOCAST_BEVRY_SUPPORT:-$HOME/Library/Application Support/Isocast Bevry}"
stamp="$(date +%Y%m%d-%H%M%S)"
output="${ISOCAST_BEVRY_OUTPUT:-${ISOCAST_CACHE_DIR:-$HOME/Library/Caches/isocast-bevry}/fork-dist/$version-bevry-$stamp}"
dest="${ISOCAST_BEVRY_APP:-$HOME/Applications/Isocast (Bevry).app}"
[ ! -e "$output" ] || { echo "bevry-app: output already exists: $output" >&2; exit 1; }

env ISOCAST_DEFAULT_SUPPORT="$support" ISOCAST_APP_TARGET=isocast-rune scripts/release.sh --ad-hoc --output "$output"
built="$output/Isocast.app"
engine="$built/Contents/Helpers/Isocast Engine.app"
camera="$engine/Contents/Library/SystemExtensions/dev.isocast.isocastd.camera.systemextension"

python3 - "$built" "$engine" <<'PY'
import plistlib, sys
from pathlib import Path
app, engine = Path(sys.argv[1]), Path(sys.argv[2])
def edit(path, **changes):
    p = plistlib.loads(path.read_bytes())
    p.update(changes)
    path.write_bytes(plistlib.dumps(p))
edit(app / "Contents/Info.plist",
     CFBundleIdentifier="dev.isocast.bevry",
     CFBundleName="Isocast (Bevry)",
     CFBundleDisplayName="Isocast (Bevry)")
edit(engine / "Contents/Info.plist",
     CFBundleIdentifier="dev.isocast.bevry.engine",
     CFBundleName="Isocast Engine (Bevry)",
     CFBundleDisplayName="Isocast Engine (Bevry)")
PY

# Sign with the stable local identity when it exists (Bevry Self-Signing), so
# the app keeps its macOS TCC permissions across rebuilds; an ad-hoc signature
# is tied to the binary's cdhash and macOS drops Screen Recording on every
# rebuild. Falls back to ad-hoc when the identity is absent.
identity="${ISOCAST_BEVRY_SIGN_IDENTITY:-Bevry Self-Signing}"
keychain="$HOME/Library/Keychains/login.keychain-db"
# Follow macos-tcc: find-certificate finds the shared self-signed identity
# even when `security find-identity` does not list it.
if security find-certificate -c "$identity" -p "$keychain" >/dev/null 2>&1; then
  echo "bevry-app: signing with $identity"
  sign() {
    codesign --force --sign "$identity" --keychain "$keychain" --timestamp=none --options runtime "$@"
  }
else
  echo "bevry-app: identity $identity not found; signing ad-hoc (permissions reset on each rebuild)"
  sign() {
    codesign --force --sign - --timestamp=none --options runtime "$@"
  }
fi
sign --entitlements "$output/work/camera.entitlements" "$camera"
sign --entitlements "$output/work/engine.entitlements" "$engine"
sign --entitlements "$root/scripts/release-entitlements.plist" "$built/Contents/MacOS/isocast"
sign --entitlements "$root/scripts/release-app-entitlements.plist" "$built"
codesign --verify --deep --strict --verbose=2 "$built"

mkdir -p "$(dirname "$dest")"
rm -rf "$dest"
ditto "$built" "$dest"
lsregister="/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister"
[ -x "$lsregister" ] && "$lsregister" -f "$dest" || true
echo "bevry-app: installed $dest"
echo "bevry-app: support folder $support"
