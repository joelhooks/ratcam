#!/bin/sh
# Build ratcam-td and wrap it in a macOS app bundle so `open` launches it into the
# logged-in GUI session (works from ssh too). Runtime data (characters, models, fits,
# performances) lives in the data root (~/Library/Application Support/ratcam unless
# RATCAM_DATA is set); an empty root is seeded from examples/data, never with models.
#   scripts/mac-bundle.sh [dest-dir]     (default: ~/Applications)
set -eu
REPO="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${1:-$HOME/Applications}"
JOBS="${JOBS:-6}"
CARGO="${CARGO:-$HOME/.cargo/bin/cargo}"
(cd "$REPO" && "$CARGO" build --release -p ratcam-td -p ratcam-agent -j "$JOBS")
APP="$DEST/RatcamTD.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$REPO/target/release/ratcam-td" "$REPO/target/release/ratcam" "$APP/Contents/MacOS/"
rm -f "$APP/Contents/Resources/fits"
ln -sfn "$REPO/examples" "$APP/Contents/Resources/examples"
"$APP/Contents/MacOS/ratcam" run data.init --target headless >/dev/null || echo "data.init failed (see: ratcam run data.paths)" >&2
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Ratcam TD</string>
  <key>CFBundleDisplayName</key><string>Ratcam TD</string>
  <key>CFBundleIdentifier</key><string>dev.ratcam.td</string>
  <key>CFBundleExecutable</key><string>ratcam-td</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$APP" >/dev/null 2>&1 || true
echo "$APP"
