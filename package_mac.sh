#!/usr/bin/env bash
# Builds mCut (release) and bundles it as a native macOS app: dist/mCut.app,
# a drag-to-Applications installer dist/mCut-<version>-macos-<arch>.dmg (+ .sha256),
# and a zip archive dist/mCut-<version>-macos-<arch>.zip (+ .sha256).
#
# Usage:
#   ./package_mac.sh [--version 0.3.0] [--no-zip] [--no-dmg] [--dmg-only]
set -euo pipefail

cd "$(dirname "$0")"
export PATH="/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"

NEW_VER=""
MAKE_ZIP=1
MAKE_DMG=1
DMG_ONLY=0
while [[ $# -gt 0 ]]; do
    case "$1" in
        --version)
            NEW_VER="${2:-}"
            shift 2
            ;;
        --no-zip)
            MAKE_ZIP=0
            shift
            ;;
        --no-dmg)
            MAKE_DMG=0
            shift
            ;;
        --dmg-only)
            DMG_ONLY=1
            MAKE_ZIP=0
            MAKE_DMG=1
            shift
            ;;
        *)
            echo "Unknown option: $1" >&2
            exit 1
            ;;
    esac
done

if [[ -n "$NEW_VER" ]]; then
    if [[ ! "$NEW_VER" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
        echo "Version must look like 0.3.0" >&2
        exit 1
    fi
    python3 -c '
import re, sys
p = "Cargo.toml"
s = open(p).read()
s = re.sub(r"(?m)^version\s*=\s*\"[^\"]+\"", f"version = \"{sys.argv[1]}\"", s, count=1)
open(p, "w").write(s)
' "$NEW_VER"
fi

VER="$(python3 -c '
import re
m = re.search(r"(?m)^version\s*=\s*\"([^\"]+)\"", open("Cargo.toml").read())
print(m.group(1))
')"
ARCH="$(uname -m)"
APP="dist/mCut.app"

if [[ "$DMG_ONLY" -eq 0 ]]; then
echo "Building mCut $VER ($ARCH, release)..."
cargo build --release

TARGET_DIR="${CARGO_TARGET_DIR:-target}"
BIN="$TARGET_DIR/release/mcut"
if [[ ! -x "$BIN" ]]; then
    echo "Release binary not found at $BIN" >&2
    exit 1
fi

echo "Assembling $APP..."
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/mcut"
chmod +x "$APP/Contents/MacOS/mcut"

if [[ -f "assets/THIRD-PARTY-NOTICES.txt" ]]; then
    cp "assets/THIRD-PARTY-NOTICES.txt" "$APP/Contents/Resources/THIRD-PARTY-NOTICES.txt"
fi

# Build mCut.icns from assets/mcut.ico (extract largest 32-bit DIB -> PNG -> standard Apple ICNS).
if [[ -f "assets/mcut.ico" ]]; then
    ICON_TMP="$(mktemp -d /tmp/mcut-icon.XXXXXX)"
    BASE_PNG="$ICON_TMP/base.png"
    python3 - "assets/mcut.ico" "$BASE_PNG" "$ICON_TMP" "$APP/Contents/Resources/mCut.icns" <<'PY'
import os, struct, subprocess, sys, zlib

ico_path, base_png, tmp_dir, icns_path = sys.argv[1:5]
data = open(ico_path, "rb").read()
_, _, count = struct.unpack_from("<HHH", data, 0)
best = None
for i in range(count):
    w, h, _, _, _, bpp, size, off = struct.unpack_from("<BBBBHHII", data, 6 + i * 16)
    w = w or 256
    h = h or 256
    if best is None or w * h > best[0] * best[1]:
        best = (w, h, bpp, size, off)

w, h, bpp, size, off = best
blob = data[off:off + size]
if blob[:8] == b"\x89PNG\r\n\x1a\n":
    open(base_png, "wb").write(blob)
else:
    hdr_sz = struct.unpack_from("<I", blob, 0)[0]
    px = blob[hdr_sz:hdr_sz + w * h * 4]
    raw = bytearray()
    for y in range(h - 1, -1, -1):
        raw.append(0)
        row = px[y * w * 4:(y + 1) * w * 4]
        for x in range(0, w * 4, 4):
            raw.extend((row[x + 2], row[x + 1], row[x], row[x + 3]))

    def png_chunk(tag, payload):
        return struct.pack(">I", len(payload)) + tag + payload + struct.pack(">I", zlib.crc32(tag + payload) & 0xFFFFFFFF)

    ihdr = struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)
    png = b"\x89PNG\r\n\x1a\n" + png_chunk(b"IHDR", ihdr) + png_chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + png_chunk(b"IEND", b"")
    open(base_png, "wb").write(png)

# Standard PNG-backed Apple ICNS types: 16, 32, 64, 128, 256, 512, 1024 px
entries = [
    (b"icp4", 16),
    (b"icp5", 32),
    (b"icp6", 64),
    (b"ic07", 128),
    (b"ic08", 256),
    (b"ic09", 512),
    (b"ic10", 1024),
]
body = bytearray()
for tag, sz in entries:
    out_png = os.path.join(tmp_dir, f"icon_{sz}.png")
    subprocess.run(["sips", "-s", "format", "png", "-z", str(sz), str(sz), base_png, "--out", out_png],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    png_bytes = open(out_png, "rb").read()
    body.extend(tag)
    body.extend(struct.pack(">I", 8 + len(png_bytes)))
    body.extend(png_bytes)

icns = b"icns" + struct.pack(">I", 8 + len(body)) + bytes(body)
open(icns_path, "wb").write(icns)
PY
    rm -rf "$ICON_TMP"
fi

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key>
    <string>mCut</string>
    <key>CFBundleDisplayName</key>
    <string>mCut</string>
    <key>CFBundleIdentifier</key>
    <string>com.mcut.editor</string>
    <key>CFBundleVersion</key>
    <string>${VER}</string>
    <key>CFBundleShortVersionString</key>
    <string>${VER}</string>
    <key>CFBundleExecutable</key>
    <string>mcut</string>
    <key>CFBundleIconFile</key>
    <string>mCut</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>LSMinimumSystemVersion</key>
    <string>13.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSSupportsAutomaticGraphicsSwitching</key>
    <true/>
    <key>LSApplicationCategoryType</key>
    <string>public.app-category.video</string>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key>
            <string>mCut Project</string>
            <key>CFBundleTypeRole</key>
            <string>Editor</string>
            <key>CFBundleTypeIconFile</key>
            <string>mCut</string>
            <key>LSHandlerRank</key>
            <string>Owner</string>
            <key>LSItemContentTypes</key>
            <array>
                <string>com.mcut.project</string>
            </array>
            <key>CFBundleTypeExtensions</key>
            <array>
                <string>mcut</string>
            </array>
        </dict>
        <dict>
            <key>CFBundleTypeName</key>
            <string>Video / Audio / Image Media</string>
            <key>CFBundleTypeRole</key>
            <string>Viewer</string>
            <key>LSHandlerRank</key>
            <string>Alternate</string>
            <key>CFBundleTypeExtensions</key>
            <array>
                <string>mp4</string>
                <string>mov</string>
                <string>m4v</string>
                <string>mkv</string>
                <string>webm</string>
                <string>wav</string>
                <string>mp3</string>
                <string>m4a</string>
                <string>aac</string>
                <string>png</string>
                <string>jpg</string>
                <string>jpeg</string>
            </array>
        </dict>
    </array>
    <key>UTExportedTypeDeclarations</key>
    <array>
        <dict>
            <key>UTTypeIdentifier</key>
            <string>com.mcut.project</string>
            <key>UTTypeDescription</key>
            <string>mCut Video Project</string>
            <key>UTTypeIconFile</key>
            <string>mCut</string>
            <key>UTTypeConformsTo</key>
            <array>
                <string>public.data</string>
                <string>public.content</string>
            </array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key>
                <array>
                    <string>mcut</string>
                </array>
            </dict>
        </dict>
    </array>
</dict>
</plist>
PLIST

# Ad-hoc sign so Apple Silicon macOS launches the bundle cleanly.
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true

echo "Bundle ready: $APP"
fi

NAME="mCut-${VER}-macos-${ARCH}"

if [[ "$MAKE_ZIP" -eq 1 ]]; then
    ZIP="dist/${NAME}.zip"
    rm -f "$ZIP" "${ZIP}.sha256"
    ditto -c -k --sequesterRsrc --keepParent "$APP" "$ZIP"
    HASH="$(shasum -a 256 "$ZIP" | awk '{print $1}')"
    printf "%s  %s.zip\n" "$HASH" "$NAME" > "${ZIP}.sha256"
    echo "Archive: $ZIP"
    echo "SHA-256: $HASH"
fi

if [[ "$MAKE_DMG" -eq 1 ]]; then
    DMG="dist/${NAME}.dmg"
    rm -f "$DMG" "${DMG}.sha256"
    DMG_WORK="$(mktemp -d /tmp/mcut-dmg.XXXXXX)"
    DMG_STAGE="$DMG_WORK/stage"
    DMG_RW="$DMG_WORK/rw.dmg"
    MOUNT_DIR=""
    DEV_NODE=""
    cleanup_dmg() {
        if [[ -n "$DEV_NODE" ]]; then
            hdiutil detach "$DEV_NODE" >/dev/null 2>&1 || hdiutil detach -force "$DEV_NODE" >/dev/null 2>&1 || true
        fi
        rm -rf "$DMG_WORK"
    }
    trap cleanup_dmg EXIT

    mkdir -p "$DMG_STAGE"
    ditto "$APP" "$DMG_STAGE/mCut.app"
    ln -s /Applications "$DMG_STAGE/Applications"

    # Build HiDPI multi-resolution TIFF background (660x400 @1x + @2x) inside the work dir,
    # or use a custom assets/dmg-bg.tiff if provided.
    mkdir -p "$DMG_STAGE/.background"
    if [[ -f "assets/dmg-bg.tiff" ]]; then
        cp "assets/dmg-bg.tiff" "$DMG_STAGE/.background/bg.tiff"
    elif [[ -f "assets/make_dmg_bg.swift" ]]; then
        swift assets/make_dmg_bg.swift "$DMG_WORK" >/dev/null
        tiffutil -cathidpicheck "$DMG_WORK/dmg-bg.png" "$DMG_WORK/dmg-bg@2x.png" -out "$DMG_STAGE/.background/bg.tiff" >/dev/null
    fi

    # Give the mounted DMG volume the mCut icon in Finder / Desktop.
    if [[ -f "$APP/Contents/Resources/mCut.icns" ]]; then
        cp "$APP/Contents/Resources/mCut.icns" "$DMG_STAGE/.VolumeIcon.icns"
    fi

    VOL_NAME="mCut"
    # Detach any previously mounted DMG with the same name so Finder styles the RW staging disk.
    if [[ -d "/Volumes/${VOL_NAME}" ]]; then
        hdiutil detach "/Volumes/${VOL_NAME}" >/dev/null 2>&1 || true
    fi
    echo "Creating styled installer disk image: $DMG..."
    hdiutil create \
        -volname "$VOL_NAME" \
        -srcfolder "$DMG_STAGE" \
        -fs HFS+ \
        -fsargs "-c c=64,a=16,e=16" \
        -ov \
        -format UDRW \
        -size 32m \
        "$DMG_RW" >/dev/null

    ATTACH_OUT="$(hdiutil attach -readwrite -noverify -noautoopen "$DMG_RW")"
    DEV_NODE="$(echo "$ATTACH_OUT" | awk '/\/Volumes\//{print $1; exit}')"
    MOUNT_DIR="$(echo "$ATTACH_OUT" | sed -n 's/.*\(\/Volumes\/.*\)$/\1/p' | head -n 1)"

    if [[ -n "$MOUNT_DIR" && -d "$MOUNT_DIR" ]]; then
        # Copy .VolumeIcon.icns directly onto the mounted HFS+ volume (hdiutil -srcfolder skips it).
        if [[ -f "$APP/Contents/Resources/mCut.icns" ]]; then
            cp "$APP/Contents/Resources/mCut.icns" "$MOUNT_DIR/.VolumeIcon.icns"
        fi
        if command -v SetFile >/dev/null 2>&1; then
            [[ -f "$MOUNT_DIR/.VolumeIcon.icns" ]] && SetFile -a V "$MOUNT_DIR/.VolumeIcon.icns" 2>/dev/null || true
            SetFile -a C "$MOUNT_DIR" 2>/dev/null || true
        fi

        if [[ -f "$MOUNT_DIR/.background/bg.tiff" ]]; then
            osascript <<APPLESCRIPT
tell application "Finder"
    tell disk "${VOL_NAME}"
        open
        delay 0.8
        set current view of container window to icon view
        set toolbar visible of container window to false
        set statusbar visible of container window to false
        set the bounds of container window to {200, 140, 860, 568}
        set viewOptions to the icon view options of container window
        set arrangement of viewOptions to not arranged
        set icon size of viewOptions to 128
        set text size of viewOptions to 13
        set background picture of viewOptions to file ".background:bg.tiff"
        set position of item "mCut.app" of container window to {175, 175}
        set position of item "Applications" of container window to {485, 175}
        close
        open
        update without registering applications
        delay 1.5
        close
    end tell
end tell
APPLESCRIPT
            # Wait briefly for Finder to finish flushing .DS_Store to disk.
            for _ in 1 2 3 4 5 6; do
                [[ -s "$MOUNT_DIR/.DS_Store" ]] && break
                sleep 0.5
            done
        fi

        sync
        sleep 1
        rm -rf "$MOUNT_DIR/.fseventsd" "$MOUNT_DIR/.Trashes" 2>/dev/null || true
        hdiutil detach "$DEV_NODE" >/dev/null 2>&1 || hdiutil detach -force "$DEV_NODE" >/dev/null
        DEV_NODE=""
    fi

    hdiutil convert "$DMG_RW" -format UDZO -imagekey zlib-level=9 -ov -o "$DMG" >/dev/null
    cleanup_dmg
    trap - EXIT

    codesign --force --sign - "$DMG" >/dev/null 2>&1 || true
    DMG_HASH="$(shasum -a 256 "$DMG" | awk '{print $1}')"
    printf "%s  %s.dmg\n" "$DMG_HASH" "$NAME" > "${DMG}.sha256"
    echo "Installer: $DMG"
    echo "SHA-256:   $DMG_HASH"
fi
