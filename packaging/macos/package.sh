#!/bin/bash
# Joins the Apple Silicon and Intel programs into one ActionCut.app and packs it as a DMG.
# package.sh <arm64 folder> <x86_64 folder> <output folder>
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd); root=$here/../..
source "$here/versions.sh"
arm=$1; intel=$2; mkdir -p "$3"; out=$(cd "$3" && pwd)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$root/Cargo.toml" | head -1)
stage=$(mktemp -d); app=$stage/ActionCut.app
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
# FFmpeg and the engine sit beside the window program, where ActionCut looks first.
for f in actioncut actioncut-mcp actioncut-app ffmpeg ffprobe; do
  lipo -create "$arm/$f" "$intel/$f" -output "$app/Contents/MacOS/$f"
  chmod 755 "$app/Contents/MacOS/$f"
done
sed "s/@VERSION@/$version/g; s/@MACOS@/$MACOSX_DEPLOYMENT_TARGET/g" "$here/Info.plist" > "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

icons=$stage/icon.iconset; mkdir "$icons"
for s in 16 32 128 256; do sips -z $s $s "$root/packaging/icon.png" --out "$icons/icon_${s}x$s.png" >/dev/null; done
for s in 16 128; do sips -z $((s * 2)) $((s * 2)) "$root/packaging/icon.png" --out "$icons/icon_${s}x$s@2x.png" >/dev/null; done
iconutil -c icns "$icons" -o "$app/Contents/Resources/icon.icns"; rm -r "$icons"

cp "$root/NOTICE" "$root/README.md" "$app/Contents/Resources/"
if [ -d "$root/kho" ]; then cp -R "$root/kho" "$app/Contents/MacOS/kho"; fi
cat > "$app/Contents/Resources/FFMPEG.txt" <<T
ActionCut runs ffmpeg and ffprobe as separate programs.

FFmpeg $FFMPEG_VERSION, built with x264 and x265, under the GNU General Public License version 2 or later:
https://www.gnu.org/licenses/old-licenses/gpl-2.0.html

Source code, unchanged:
  FFmpeg  $FFMPEG_URL  commit $FFMPEG_COMMIT
  x264    $X264_URL  commit $X264_COMMIT
  x265    $X265_URL  commit $X265_COMMIT
Build script: packaging/macos/ffmpeg.sh in https://github.com/longphamit/actioncut
T

# Without an Apple developer account this is an ad hoc signature: Apple Silicon needs one to run at all.
for f in ffmpeg ffprobe actioncut actioncut-mcp; do codesign --force -s - "$app/Contents/MacOS/$f"; done
codesign --force -s - "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$stage/Applications"
cp "$here/huong-dan.txt" "$stage/Hướng dẫn cài.txt"
hdiutil create -volname "ActionCut $version" -srcfolder "$stage" -fs HFS+ -format UDZO -ov "$out/ActionCut-$version-macOS.dmg"
