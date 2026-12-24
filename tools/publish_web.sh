#!/usr/bin/env bash
# Copy the built web frontend into a Hugo blog's static/ tree, ready to embed.
#
#   tools/publish_web.sh <hugo-root> [options]
#
# Options:
#   --subdir NAME   Destination under static/ (default: emulator)
#   --rom FILE      Copy a (redistributable) ROM as default.gba beside the build
#   --build         Run yagbae-frontend/web/build.sh first
#   --page NAME     Also write content/NAME/index.md + layouts/NAME/NAME.html (a dedicated page,
#                   PaperMod-styled — the clean version of the CHIP8 page)
#   --shortcode     Also write layouts/shortcodes/<subdir>.html (an inline embed for a post)
#   -h, --help
#
# The blog embeds it with the shortcode `{{< emulator >}}` (or by hand). Files land in
# `<hugo-root>/static/<subdir>/`:
#
#   yagbae.js                              the embed bootstrap
#   pkg/yagbae_frontend.js                 wasm-bindgen JS glue (ES module)
#   pkg/yagbae_frontend_bg.wasm            the emulator
#   pkg/snippets/<crate>-<hash>/src/store/web.js   IndexedDB persistence
#   default.gba                            optional, if --rom was given
#
# `static/` (not `assets/`) is deliberate: Hugo would fingerprint/rewrite files under `assets/`
# and break the glue's relative `snippets/` import. Serve `.wasm` as `application/wasm` (most
# hosts do); no COOP/COEP is needed (single-threaded wasm).
set -euo pipefail

repo="$(cd "$(dirname "$0")/.." && pwd)"
web="$repo/yagbae-frontend/web"

usage() {
  cat <<'USAGE'
Copy the built web frontend into a Hugo blog's static/ tree.

  tools/publish_web.sh <hugo-root> [options]

  --subdir NAME   Destination under static/ (default: emulator)
  --rom FILE      Copy a ROM as default.gba beside the build
  --build         Run yagbae-frontend/web/build.sh first
  --page NAME     Also write content/NAME/index.md + layouts/NAME/NAME.html
  --shortcode     Also write layouts/shortcodes/<subdir>.html
  -h, --help
USAGE
}

hugo=""
subdir="emulator"
rom=""
page=""
build=0
shortcode=0
while [ $# -gt 0 ]; do
  case "$1" in
    --subdir) subdir="${2:?--subdir needs a value}"; shift 2 ;;
    --rom) rom="${2:?--rom needs a file}"; shift 2 ;;
    --build) build=1; shift ;;
    --page) page="${2:?--page needs a name}"; shift 2 ;;
    --shortcode) shortcode=1; shift ;;
    -h|--help) usage; exit 0 ;;
    -*) echo "unknown option: $1" >&2; usage >&2; exit 2 ;;
    *) [ -z "$hugo" ] || { echo "unexpected argument: $1" >&2; exit 2; }; hugo="$1"; shift ;;
  esac
done
[ -n "$hugo" ] || { usage >&2; exit 2; }
subdir="${subdir#/}"; subdir="${subdir%/}"
[ -d "$hugo" ] || { echo "no such Hugo root: $hugo" >&2; exit 1; }
if [ ! -e "$hugo/hugo.toml" ] && [ ! -e "$hugo/config.toml" ] && [ ! -e "$hugo/config.yaml" ]; then
  echo "warning: $hugo doesn't look like a Hugo site (no hugo.toml/config.toml)" >&2
fi

[ "$build" = 1 ] && "$web/build.sh"
if [ ! -f "$web/pkg/yagbae_frontend_bg.wasm" ]; then
  echo "no build at $web/pkg — run --build (or $web/build.sh)" >&2
  exit 1
fi

dest="$hugo/static/$subdir"
mkdir -p "$dest"
# Replace the build wholesale: a stale snippet from an earlier build must not linger.
rm -rf "$dest/pkg"
cp -R "$web/pkg" "$dest/pkg"
cp "$web/embed.js" "$dest/yagbae.js"
if [ -n "$rom" ]; then
  [ -f "$rom" ] || { echo "no such ROM: $rom" >&2; exit 1; }
  cp "$rom" "$dest/default.gba"
fi

if [ -n "$page" ]; then
  mkdir -p "$hugo/content/$page" "$hugo/layouts/$page"
  sed -e "s|__PAGE__|$page|g" -e "s|__SUBDIR__|$subdir|g" "$repo/tools/hugo/index.md" > "$hugo/content/$page/index.md"
  sed -e "s|__PAGE__|$page|g" -e "s|__SUBDIR__|$subdir|g" "$repo/tools/hugo/yagbae.html" > "$hugo/layouts/$page/$page.html"
fi

if [ "$shortcode" = 1 ]; then
  mkdir -p "$hugo/layouts/shortcodes"
  cat > "$hugo/layouts/shortcodes/$subdir.html" <<EOF
<div class="yagbae" data-yagbae>
  <canvas></canvas>
  <label class="yagbae-open">Open ROM<input type="file" accept=".gba,.agb,.bin" hidden></label>
</div>
<style>
  .yagbae canvas { display: block; width: 100%; aspect-ratio: 3 / 2; background: #000; touch-action: none; }
  .yagbae-open {
    display: inline-block; margin-top: 0.5rem; font: 13px system-ui, sans-serif; padding: 0.4rem 0.8rem;
    border-radius: 0.5rem; cursor: pointer; color: #eee; background: rgba(0, 0, 0, 0.5);
    border: 1px solid rgba(255, 255, 255, 0.25);
  }
</style>
<script type="module" src="{{ "$subdir/yagbae.js" | relURL }}"></script>
EOF
fi

echo "published to $dest:"
find "$dest" -type f | sed "s|^$hugo/||" | sort
if [ -n "$page" ]; then
  echo
  echo "page written: content/$page/index.md + layouts/$page/$page.html — visit /$page/ (add a menu entry if you want it in the nav)"
fi
if [ "$shortcode" = 1 ]; then
  echo
  echo "shortcode written: $hugo/layouts/shortcodes/$subdir.html — use it as {{< $subdir >}}"
fi
