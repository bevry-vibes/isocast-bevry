#!/bin/bash
# Build this fork as "Isocast (Bevry)", a standalone ad-hoc app bundle beside
# the upstream "/Applications/Isocast.app". It has its own bundle ids and its
# own support folder (baked in as the default support folder), so both apps
# can run at the same time without sharing state, sockets, or TCC identity.
#
# Usage: scripts/bevry-app.sh
# Output: $ISOCAST_BEVRY_APP (default ~/Applications/Isocast (Bevry).app)
set -euo pipefail

cd "$(dirname "$0")/.."
root="$PWD"
version="$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\([^"]*\)"/\1/p' Cargo.toml)"
support="${ISOCAST_BEVRY_SUPPORT:-$HOME/Library/Application Support/Isocast Bevry}"
stamp="$(date +%Y%m%d-%H%M%S)"
output="${ISOCAST_BEVRY_OUTPUT:-<SCRATCH_VOLUME>/Projects/isocast/fork-dist/$version-bevry-$stamp}"
dest="${ISOCAST_BEVRY_APP:-$HOME/Applications/Isocast (Bevry).app}"
[ ! -e "$output" ] || { echo "bevry-app: output already exists: $output" >&2; exit 1; }

env ISOCAST_DEFAULT_SUPPORT="$support" scripts/release.sh --ad-hoc --output "$output"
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

sign() {
  codesign --force --sign - --timestamp=none --options runtime "$@"
}
sign --entitlements "$output/work/camera.entitlements" "$camera"
sign --entitlements "$output/work/engine.entitlements" "$engine"
sign --entitlements "$root/scripts/release-entitlements.plist" "$built/Contents/MacOS/isocast"
sign --entitlements "$root/scripts/release-app-entitlements.plist" "$built"
codesign --verify --deep --strict --verbose=2 "$built"

mkdir -p "$(dirname "$dest")"
rm -rf "$dest"
ditto "$built" "$dest"
echo "bevry-app: installed $dest"
echo "bevry-app: support folder $support"
