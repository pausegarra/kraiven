#!/bin/sh
set -eu

cd "$(dirname "$0")/.."

compatibility=false
if [ "$#" -gt 0 ]; then
  if [ "$#" -ne 3 ] || [ "$1" != "build" ] || [ "$2" != "--bundles" ] || [ "$3" != "app,dmg" ]; then
    printf '%s\n' 'Usage: npm run bundle or npm run tauri build -- --bundles app,dmg' >&2
    exit 2
  fi
  compatibility=true
fi

if [ "$(uname -s)" != Darwin ]; then
  printf '%s\n' 'The Kraiven installer is built on macOS.' >&2
  exit 1
fi

export MACOSX_DEPLOYMENT_TARGET=13.0
target_dir="${CARGO_TARGET_DIR:-"$PWD/target"}"
case "$target_dir" in
  /*) ;;
  *) target_dir="$PWD/$target_dir" ;;
esac
export CARGO_TARGET_DIR="$target_dir"
cargo build --release --locked --bin kraiven

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
architecture=$(uname -m)
output="$target_dir/release/bundle"
work=$(mktemp -d "$target_dir/kraiven-bundle.XXXXXX")
trap 'rm -rf "$work"' EXIT
disk="$work/disk"
app="$disk/Kraiven.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$output/macos" "$output/dmg"
install -m 755 "$target_dir/release/kraiven" "$app/Contents/MacOS/kraiven"
install -m 644 assets/Kraiven.icns "$app/Contents/Resources/Kraiven.icns"
install -m 644 assets/LUCIDE-LICENSE.txt "$app/Contents/Resources/LUCIDE-LICENSE.txt"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleDisplayName</key><string>Kraiven</string>
  <key>CFBundleExecutable</key><string>kraiven</string>
  <key>CFBundleIconFile</key><string>Kraiven.icns</string>
  <key>CFBundleIdentifier</key><string>dev.kraiven.desktop</string>
  <key>CFBundleName</key><string>Kraiven</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST

plutil -lint "$app/Contents/Info.plist"
if [ -n "${KRAIVEN_SIGN_IDENTITY:-}" ]; then
  codesign --force --options runtime --timestamp --sign "$KRAIVEN_SIGN_IDENTITY" "$app"
else
  codesign --force --sign - "$app"
fi
codesign --verify --strict "$app"
ln -s /Applications "$disk/Applications"
name="Kraiven_${version}_${architecture}.dmg"
hdiutil create -quiet -volname Kraiven -format UDZO -srcfolder "$disk" "$work/$name"
attempt=1
while ! hdiutil verify "$work/$name"; do
  if [ "$attempt" -ge 3 ]; then
    exit 1
  fi
  attempt=$((attempt + 1))
  sleep 1
done

rm -rf "$output/macos/Kraiven.app"
ditto "$app" "$output/macos/Kraiven.app"
mv -f "$work/$name" "$output/dmg/$name"
if [ "$compatibility" = true ]; then
  legacy="src-tauri/target/release/bundle/dmg"
  mkdir -p "$legacy"
  cp -p "$output/dmg/$name" "$legacy/$name"
fi
printf 'Installer: %s\n' "$output/dmg/$name"
