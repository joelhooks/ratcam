#!/bin/sh
# Build ratcam-td and wrap it in a macOS app bundle so `open` launches it into the
# logged-in GUI session (works from ssh too). The bundle's fits/ links back to this
# checkout, so saved outfits and new items land in the repo.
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
ln -sfn "$REPO/fits" "$APP/Contents/Resources/fits"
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
