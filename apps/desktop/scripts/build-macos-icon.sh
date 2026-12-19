#!/bin/sh
# Builds the macOS icon (icon.icns, Assets.car, IconInfo.plist) from the SVGs in src-tauri/icons/source.
# Usage: ICON_SKILL=/path/to/app-icon-sizing scripts/build-macos-icon.sh [verify]
set -eu

cd "$(dirname "$0")/.."
: "${ICON_SKILL:?Set ICON_SKILL to the app-icon-sizing skill directory.}"
source_dir=src-tauri/icons/source
work_dir="$(mktemp -d)"
trap 'rm -rf "$work_dir"' EXIT
trap 'exit 1' HUP INT TERM
iconset="$work_dir/AppIcon.iconset"
mkdir "$iconset"

render() {
  rsvg-convert -w "$2" -h "$2" -o "$iconset/$3" "$1"
}
# The 16pt and 32pt @1x slots are what small lists (System Settings, Open With) draw on a non-Retina
# display. They use the artwork without the transparent border, or the icon looks smaller than others.
# Their outermost pixel ring stays slightly translucent (the plate in icon-small.svg) and only the
# inside is opaque: with a fully opaque edge, macOS 27 drew a light frame around these two sizes.
for px in 16 32; do
  inset=$((1024 / px))
  core="<rect x=\"$inset\" y=\"$inset\" width=\"$((1024 - 2 * inset))\" height=\"$((1024 - 2 * inset))\" rx=\"$((229 - inset))\" fill=\"url(#bg)\"/>"
  sed "s|<!-- opaque-core -->|$core|" "$source_dir/icon-small.svg" > "$iconset/small.svg"
  render "$iconset/small.svg" "$px" "icon_${px}x${px}.png"
done
rm "$iconset/small.svg"
for pt in 16 32 128 256 512; do
  render "$source_dir/icon.svg" $((pt * 2)) "icon_${pt}x${pt}@2x.png"
done
for pt in 128 256 512; do
  render "$source_dir/icon.svg" "$pt" "icon_${pt}x${pt}.png"
done

# rsvg-convert writes untagged PNGs. The icon tool requires an explicit sRGB chunk, and a stray gAMA
# chunk makes some decoders (1Password) draw the background too bright.
python3 - "$iconset" <<'PY'
import pathlib, struct, sys, zlib

SIGNATURE = b"\x89PNG\r\n\x1a\n"
for path in sorted(pathlib.Path(sys.argv[1]).glob("*.png")):
    data = path.read_bytes()
    assert data[:8] == SIGNATURE, path
    out, offset = [SIGNATURE], 8
    while offset < len(data):
        (length,) = struct.unpack(">I", data[offset:offset + 4])
        kind = data[offset + 4:offset + 8]
        chunk = data[offset:offset + 12 + length]
        offset += 12 + length
        if kind in (b"sRGB", b"gAMA", b"iCCP", b"cHRM"):
            continue
        out.append(chunk)
        if kind == b"IHDR":
            body = b"sRGB\x00"
            out.append(struct.pack(">I", 1) + body + struct.pack(">I", zlib.crc32(body)))
    path.write_bytes(b"".join(out))
PY

swift "$ICON_SKILL/scripts/macos-icon.swift" "${1:-build}" "$iconset" src-tauri/icons AppIcon
