#!/usr/bin/env bash
# Renders the language gallery: every built-in and first-party WebAssembly
# language's sample in the editor, dark and light, into a static page
# (crates/fe-language-gallery, crates/fe-gpui/examples/language_gallery).
#
#   scripts/language-gallery.sh                     # every language
#   scripts/language-gallery.sh --open              # then open the page
#   scripts/language-gallery.sh --lang rust,blade --themes dark
#   scripts/language-gallery.sh --check             # fail on problems
#                                                   # known-problems.toml lacks
#
# - The page goes to target/language-gallery/ (index.html, manifest.json,
#   img/<id>.<theme>.png) unless --out says otherwise; it's never committed.
# - WebAssembly languages are drawn from target/grammar-wasm/, which
#   scripts/build-grammar-wasm.sh builds; one not built is drawn plain, with a
#   no-module problem.
# - Other arguments go to the example as they are.
set -euo pipefail

cd "$(dirname "$0")/.."

open=0
out=target/language-gallery
args=()
while [ $# -gt 0 ]; do
  case $1 in
  --open) open=1 ;;
  --out)
    [ $# -ge 2 ] || { echo "language-gallery: --out needs a directory" >&2; exit 2; }
    out=$2
    shift
    ;;
  *) args+=("$1") ;;
  esac
  shift
done

cargo run -q -p fe-gpui --example language_gallery -- --out "$out" ${args[@]+"${args[@]}"}

page=$out/index.html
# Not written where the example skipped (no renderer).
if [ "$open" = 1 ] && [ -f "$page" ]; then
  if command -v open >/dev/null 2>&1; then
    open "$page"
  elif command -v xdg-open >/dev/null 2>&1; then
    xdg-open "$page"
  else
    echo "language-gallery: open $page in a browser" >&2
  fi
fi
