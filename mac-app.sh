#!/bin/sh
# Baut RSS-Reader.app mit Icon fürs Dock. Aufruf: ./mac-app.sh, das Ergebnis liegt in target/.
set -eu
cd "$(dirname "$0")"
[ "$(uname)" = Darwin ] || { echo "Das Skript läuft nur auf dem Mac."; exit 1; }

cargo build --release --locked -p reader-gui

app=target/RSS-Reader.app
version=$(sed -n 's/^version = "\(.*\)"/\1/p' gui/Cargo.toml | head -1)
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/reader-gui "$app/Contents/MacOS/"

icons=target/icon.iconset
rm -rf "$icons"
mkdir -p "$icons"
for size in 16 32 128 256 512; do
    sips -s format png -z $size $size gui/assets/icon.svg --out "$icons/icon_${size}x${size}.png" >/dev/null
    double=$((size * 2))
    sips -s format png -z $double $double gui/assets/icon.svg --out "$icons/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/icon.icns"
rm -rf "$icons"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>RSS-Reader</string>
    <key>CFBundleDisplayName</key><string>RSS-Reader</string>
    <key>CFBundleIdentifier</key><string>de.rustrss.reader</string>
    <key>CFBundleExecutable</key><string>reader-gui</string>
    <key>CFBundleIconFile</key><string>icon</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>LSApplicationCategoryType</key><string>public.app-category.news</string>
</dict>
</plist>
PLIST

# Ohne Entwicklerkonto nur lokal signiert, das reicht auf dem eigenen Mac.
codesign --force --sign - "$app"
echo "Fertig: $app"
echo "Zum Installieren in den Ordner „Programme“ ziehen."
