#!/usr/bin/env bash
# Renders the launcher PNGs from ic_launcher.svg: legacy square and round
# mipmaps for API 24-25 (no adaptive icons there) and the 512px store icon.
# Needs resvg and ImageMagick.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
res="$here/../app/src/main/res"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# The legacy icon shows the middle 84 of the 108 canvas, as a launcher mask would.
sed 's|viewBox="0 0 108 108"|viewBox="12 12 84 84"|' "$here/ic_launcher.svg" >"$tmp/legacy.svg"

render() { # size, shape (square|round), output
    local size=$1 shape=$2 out=$3
    resvg -w "$size" -h "$size" "$tmp/legacy.svg" "$tmp/full.png"
    if [[ $shape == round ]]; then
        magick -size "${size}x${size}" xc:none -fill white \
            -draw "circle $((size / 2)),$((size / 2)) $((size / 2)),0" "$tmp/mask.png"
    else
        local r=$((size * 18 / 100))
        magick -size "${size}x${size}" xc:none -fill white \
            -draw "roundrectangle 0,0 $((size - 1)),$((size - 1)) $r,$r" "$tmp/mask.png"
    fi
    magick "$tmp/full.png" "$tmp/mask.png" -compose DstIn -composite -strip "$out"
}

for d in mdpi:48 hdpi:72 xhdpi:96 xxhdpi:144 xxxhdpi:192; do
    dir="$res/mipmap-${d%%:*}"
    mkdir -p "$dir"
    render "${d##*:}" square "$dir/ic_launcher.png"
    render "${d##*:}" round "$dir/ic_launcher_round.png"
done

# Play Store: full-bleed square; the store applies its own corner mask.
resvg -w 512 -h 512 "$tmp/legacy.svg" "$here/ic_launcher-playstore.png"
echo "icons written under $res and $here"
