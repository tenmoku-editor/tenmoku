#!/bin/sh
# Tests scripts/check-user-docs.sh against a good tree and one broken tree per rule.
here=$(cd "$(dirname "$0")" && pwd)
check=$here/check-user-docs.sh
tmp=$(mktemp -d) || exit 1
trap 'rm -rf "$tmp"' EXIT
fails=0
# Restored by hand: some shells keep "PATH=x func" set after the call.
path=$PATH

good() {
  rm -rf "$tmp/b"; mkdir -p "$tmp/b/src/reference"
  printf '# Summary\n\n- [A](a.md)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"
  printf '# A\n\n> Status: stub\n\nSee [r](reference/r.md#r).\n' > "$tmp/b/src/a.md"
  printf '# R\n\nGenerated.\n' > "$tmp/b/src/reference/r.md"
}
expect() { # name want(0|1|2) [pattern]
  sh "$check" "$tmp/b" > "$tmp/out" 2>&1; rc=$?
  if [ "$rc" -ne "$2" ] || { [ -n "$3" ] && ! grep -q "$3" "$tmp/out"; }; then
    echo "FAIL: $1 (rc=$rc)"; cat "$tmp/out"; fails=$((fails+1))
  else echo "ok: $1"; fi
}

good; expect "good tree" 0
good; printf -- '- [B](b.md)\n' >> "$tmp/b/src/SUMMARY.md"; expect "missing file" 1 "no file: b.md"
good; printf '# B\n\n> Status: stub\n' > "$tmp/b/src/b.md"; expect "unlisted file" 1 "not in SUMMARY: b.md"
good; printf '# A\n\n> Status: stub\n\n[x](nope.md)\n' > "$tmp/b/src/a.md"; expect "broken link" 1 "broken link in a.md"
good; printf '> Status: stub\n\ntext\n' > "$tmp/b/src/a.md"; expect "no H1" 1 "no H1: a.md"
good; printf '# A\n\ntext\n' > "$tmp/b/src/a.md"; expect "no Status" 1 "no Status line: a.md"
good; printf '# A\n\n> Status: stub\n\n[x](#a) [y](reference/r.md#r)\n' > "$tmp/b/src/a.md"; expect "valid fragments pass" 0
good; printf '# A\n\n> Status: stub\n\n[z](#)\n' > "$tmp/b/src/a.md"; expect "empty same-page fragment fails" 1 "broken fragment in a.md: #"
good; printf '# A\n\n> Status: stub\n\n[z](reference/r.md#)\n' > "$tmp/b/src/a.md"; expect "empty cross-page fragment fails" 1 "broken fragment in a.md: reference/r.md#"
good; printf '# Summary\n\n- [A](a.md#)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"; expect "empty SUMMARY fragment fails" 1 "broken fragment in SUMMARY.md: a.md#"
good; printf '# A\n\n> Status: stub\n\n[x](#sec)\n' > "$tmp/b/src/a.md"; expect "bad same-page fragment fails" 1 "broken fragment in a.md: #sec"
good; printf '# A\n\n> Status: stub\n\n[y](reference/r.md#whatever)\n' > "$tmp/b/src/a.md"; expect "bad cross-page fragment fails" 1 "broken fragment in a.md"
good; printf '# A\n\n> Status: stub\n\n[y](reference/r.md#A)\n' > "$tmp/b/src/a.md"; expect "fragment case matters" 1 "broken fragment"
good; printf '# A\n\n> Status: stub\n\n## Setup\n\n## Setup\n\n## Setup\n\n[1](#setup) [2](#setup-1) [3](#setup-2)\n' > "$tmp/b/src/a.md"; expect "duplicate headings are numbered" 0
good; printf '# A\n\n> Status: stub\n\n## Setup\n\n## Setup\n\n[x](#setup-2)\n' > "$tmp/b/src/a.md"; expect "duplicate number past the last fails" 1 "broken fragment"
good; printf '# A\n\n> Status: stub\n\n## Setup\n\n## Setup\n\n[x](#setup-)\n' > "$tmp/b/src/a.md"; expect "malformed duplicate suffix fails" 1 "broken fragment"
good; printf '# A\n\n> Status: stub\n\n## Caf\303\251 au lait\n\n## \320\237\321\200\320\270\320\262\320\265\321\202, \320\274\320\270\321\200\n\n[x](#caf\303\251-au-lait) [y](#\320\277\321\200\320\270\320\262\320\265\321\202-\320\274\320\270\321\200)\n' > "$tmp/b/src/a.md"; expect "Unicode letters are kept" 0
good; printf '# A\n\n> Status: stub\n\n## Caf\303\251\n\n[x](#cafe)\n' > "$tmp/b/src/a.md"; expect "Unicode letters are not folded to ASCII" 1 "broken fragment"
good; printf '# A\n\n> Status: stub\n\n## What'"'"'s new? (v2.0): a/b, "c"; d! *e* + f\n\n[x](#whats-new-v20-ab-c-d-e--f)\n' > "$tmp/b/src/a.md"; expect "covered punctuation is dropped, spaces become dashes" 0
good; printf '# A\n\n> Status: stub\n\n## What is it?\n\n[x](#what-is-it?)\n' > "$tmp/b/src/a.md"; expect "retained punctuation fails" 1 "broken fragment"
good; printf '# A\n\n> Status: stub\n\n## a.b c\n\n[x](#a-b-c)\n' > "$tmp/b/src/a.md"; expect "punctuation is dropped, not turned into a dash" 1 "broken fragment"
good; printf '# A\n\n> Status: stub\n\n## Done! \342\200\234Quoted\342\200\235 \342\200\224 it\342\200\231s\342\200\246\n\n[x](#done-quoted--its)\n' > "$tmp/b/src/a.md"; expect "covered Unicode punctuation is dropped" 0
good; printf '# A\n\n> Status: stub\n\n## a \342\200\224 b\n\n[x](#a-\342\200\224-b)\n' > "$tmp/b/src/a.md"; expect "Unicode punctuation in a fragment fails" 1 "broken fragment"
good; printf '# A\n\n> Status: stub\n\n## Snake_case and-dash\n\n[x](#snake_case-and-dash)\n' > "$tmp/b/src/a.md"; expect "underscore and dash are kept" 0
good; printf '# A\n\n> Status: stub\n\n## Closed ##\n\n[x](#closed)\n' > "$tmp/b/src/a.md"; expect "closing hashes are dropped" 0
good; printf '# A\n\n> Status: stub\n\n## \303\211cole \316\206\316\262\316\263 P\305\231i \305\273\303\263\305\202w\n\n[x](#\303\251cole-\316\254\316\262\316\263-p\305\231i-\305\274\303\263\305\202w)\n' > "$tmp/b/src/a.md"; expect "uppercase Unicode headings are lowercased" 0
good; printf '# A\n\n> Status: stub\n\n## \303\211cole\n\n[x](#\303\211cole)\n' > "$tmp/b/src/a.md"; expect "uppercase Unicode fragment fails" 1 "broken fragment"
good; printf '# A\n\n> Status: stub\n\n## x\n\n## x\n\n## x-1\n\n[x](#x)\n' > "$tmp/b/src/a.md"; expect "a colliding numbered duplicate is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## A &amp; B\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "entity is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## a\\.b\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "backslash escape is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## \325\200\325\241\325\265\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "letter outside the table is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## \344\270\255\346\226\207\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "CJK letter is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## \316\237\316\224\316\237\316\243\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "capital sigma is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n> ## Quoted\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "block quote heading is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n- ## Listed\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "list heading is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n  ## Indented\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "indented heading is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\nTitle\n---\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "setext heading is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n> Title\n> ===\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "quoted setext heading is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## See [a](a.md)\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "link in a heading is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## `remote.ports`\n\n## `editor.tab_size`\n\n## The `_a_ -- b` key\n\n[x](#remoteports) [y](#editortab_size) [z](#the-_a_----b-key)\n' > "$tmp/b/src/a.md"; expect "code-span headings anchor without backticks and links to them pass" 0
good; printf '# A\n\n> Status: stub\n\n[x](reference/r.md#remoteports)\n' > "$tmp/b/src/a.md"; printf '# R\n\n## `remote.ports`\n' > "$tmp/b/src/reference/r.md"; expect "link to another page's code-span heading passes" 0
good; printf '# A\n\n> Status: stub\n\n## `remote.ports`\n\n[x](#remote-ports)\n' > "$tmp/b/src/a.md"; expect "wrong fragment to a code-span heading fails" 1 "broken fragment in a.md: #remote-ports"
good; printf '# A\n\n> Status: stub\n\n## `code\n\n[x](#code)\n' > "$tmp/b/src/a.md"; expect "unbalanced backtick is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## `a` b`\n\n[x](#a-b)\n' > "$tmp/b/src/a.md"; expect "odd backtick after a code span is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## `` a`b ``\n\n[x](#ab)\n' > "$tmp/b/src/a.md"; expect "backtick inside a code span is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## a ` b ` c\n\n[x](#a-b-c)\n' > "$tmp/b/src/a.md"; expect "space just inside a code span is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## _`a`_\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "underscore emphasis around a code span is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## `a` -- b\n\n[x](#a----b)\n' > "$tmp/b/src/a.md"; expect "double dash outside a code span is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## `debug.adapters.<name>` `[a]{b}&\\\\c`\n\n[x](#debugadaptersname-abc)\n' > "$tmp/b/src/a.md"; expect "ASCII punctuation in a code span is dropped" 0
good; printf '# A\n\n> Status: stub\n\n## `a \342\206\222 b`\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "unlisted symbol in a code span is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## Custom {#my-id}\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "heading attribute is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## a <b>b</b>\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "HTML in a heading is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## a -- b\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "double dash is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## _Emph_\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "underscore emphasis is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## ?!\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "empty anchor is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n##\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "empty heading is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n<!--\n## Hidden\n-->\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "HTML comment is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\nTerm\n: meaning\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "definition list is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n- item\n\n  ```\n## Maybe\n  ```\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "indented fence is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n> ```\n> x\n> ```\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "quoted fence is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## a \342\206\222 b\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "unlisted symbol is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n## a\r\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "CR line ending is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n[x](reference/r.md#r)\n' > "$tmp/b/src/a.md"; printf '# R\n\n## A &amp; B\n' > "$tmp/b/src/reference/r.md"; expect "unsupported heading on another page" 1 "unsupported heading for the fragment check in a.md"
good; printf '# A\n\n> Status: stub\n\n## A &amp; B\n\n[r](reference/r.md)\n' > "$tmp/b/src/a.md"; expect "unsupported heading without a fragment into it passes" 0
good; printf '# A\n\n> Status: stub\n\n[x](#a)\n\n``` a`b\n## Maybe\n' > "$tmp/b/src/a.md"; expect "backtick in a fence info string is unsupported" 1 "unsupported heading for the fragment check"
good; printf '# A\n\n> Status: stub\n\n- one\n- two\n\n---\n\n| a |\n|---|\n| b |\n\n[x](#a)\n' > "$tmp/b/src/a.md"; expect "a list, a rule and a table are not headings" 0
good; printf '# A\n\n> Status: stub\n\n```\n## Hidden\n```\n\n[x](#hidden)\n' > "$tmp/b/src/a.md"; expect "heading in a fence has no anchor" 1 "broken fragment"
good; printf '# A\n\n> Status: stub\n\n[x](reference/r.md#sub-part)\n' > "$tmp/b/src/a.md"; printf '# R\n\n### Sub part\n' > "$tmp/b/src/reference/r.md"; expect "fragment on another page's heading" 0
good; printf '# A\n\n> Status: stub\n\n[x](a.md#nope) [y](nope.md#r)\n' > "$tmp/b/src/a.md"; expect "broken file reported once" 1 "broken link in a.md: nope.md#r"
good; printf '# Summary\n\nSee [R](reference/gone.md).\n\n- [A](a.md)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"; expect "non-chapter SUMMARY link is resolved" 1 "broken link in SUMMARY.md: reference/gone.md"
good; printf '# Summary\n\nSee [R](reference/r.md) and [site](https://x.dev).\n\n- [A](a.md)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"; expect "valid non-chapter SUMMARY link passes" 0
good; printf '# [Part](gone.md)\n\n- [A](a.md)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"; expect "SUMMARY part title link is resolved" 1 "broken link in SUMMARY.md: gone.md"
good; mkdir "$tmp/fake"; printf '#!/bin/sh\nexit 3\n' > "$tmp/fake/awk"; chmod +x "$tmp/fake/awk"; PATH="$tmp/fake:$PATH"; expect "failing utility is not success" 2; PATH=$path
good; mkdir -p "$tmp/fake2"; printf '#!/bin/sh\ncase "$1" in *\\./*) exit 3 ;; esac\nexec /usr/bin/env -i PATH=/usr/bin:/bin sed "$@"\n' > "$tmp/fake2/sed"; chmod +x "$tmp/fake2/sed"; PATH="$tmp/fake2:$PATH"; expect "failing listing sed is not success" 2; PATH=$path
good; printf 'x' > "$tmp/b/src/pic.png"; expect "unlisted non-markdown file" 1 "not in SUMMARY: pic.png"
good; mkdir "$tmp/b/src/sub"; printf '# S\n' > "$tmp/b/src/sub/SUMMARY.md"; expect "unlisted nested SUMMARY" 1 "not in SUMMARY: sub/SUMMARY.md"
good; printf '# A\n\n> Status: stub\n\n[r]: x.md\n' > "$tmp/b/src/a.md"; expect "reference definition fails" 1 "reference-style"
good; printf '# A\n\n> Status: stub\n\n[x](<a b.md>)\n' > "$tmp/b/src/a.md"; expect "angle destination fails" 1 "angle-bracketed"
good; printf '# A\n\n> Status: stub\n\n[x](reference/\nr.md)\n' > "$tmp/b/src/a.md"; expect "multi-line destination fails" 1 "not closed"
good; printf '# Summary\n\n- [A][a]\n- [R](reference/r.md)\n\n[a]: a.md\n' > "$tmp/b/src/SUMMARY.md"; expect "reference-style SUMMARY fails" 1 "SUMMARY.md: unsupported"
good; printf '```\n# A\n> Status: stub\n```\n' > "$tmp/b/src/a.md"; expect "H1 and Status only in a fence fail" 1 "no H1: a.md"
good; printf '# A\n\n> Status: stub\n\n[x](a(b).md)\n' > "$tmp/b/src/a.md"; expect "parenthesis in destination fails" 1 "parenthesis"
good; printf '# Summary\n\n-  [A](a.md)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"; expect "odd SUMMARY spacing fails" 1 "SUMMARY list entry"
good; printf '````\n```\n# A\n> Status: stub\n````\n' > "$tmp/b/src/a.md"; expect "shorter inner fence does not close" 1 "no H1: a.md"
good; printf '~~~\n```\n~~~\n# A\n> Status: stub\n' > "$tmp/b/src/a.md"; expect "fence closes on matching char" 0
good; printf '# A\n\n````\n```\n> Status: stub\n````\n' > "$tmp/b/src/a.md"; expect "Status only in a fence fails" 1 "no Status line: a.md"
good; printf '# A\n\n> Status: stub\n\n````\n```\n[x](nope.md)\n````\n' > "$tmp/b/src/a.md"; expect "link in a fence is skipped" 0
good; printf '# A\n\n> Status: stub\n\n~~~\n```\n[x](nope.md)\n```\n~~~\n' > "$tmp/b/src/a.md"; expect "mismatched fence keeps skipping links" 0
good; printf '# A\n\n> Status: stub\n\n```\n[x](nope.md)\n```\n\n[y](nope.md)\n' > "$tmp/b/src/a.md"; expect "link after the fence is checked" 1 "broken link in a.md"
good; printf '# Summary\n\n- [A](a.md)\n- [R](reference/r.md)\n\n```\n- example\n```\n' > "$tmp/b/src/SUMMARY.md"; expect "fenced list line in SUMMARY passes" 0
good; printf '# Summary\n\n- [A](a.md)\n- [R](reference/r.md)\n\n```\n- [Ghost](ghost.md)\n```\n' > "$tmp/b/src/SUMMARY.md"; expect "fenced chapter-shaped line in SUMMARY is ignored" 0
good; printf '# Summary\n\n- [A](a.md)\n- [R](reference/r.md)\n- [B](b.md)\n\n```\n- [B](b.md)\n```\n' > "$tmp/b/src/SUMMARY.md"; expect "fenced entry does not hide a missing file" 1 "no file: b.md"
good; printf '# B\n\n> Status: stub\n' > "$tmp/b/src/b.md"; printf '# Summary\n\n- [A](a.md)\n- [R](reference/r.md)\n\n```\n- [B](b.md)\n```\n' > "$tmp/b/src/SUMMARY.md"; expect "page listed only in a fence is unlisted" 1 "not in SUMMARY: b.md"
good; printf '# Summary\n\n- [A](a.md#a)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"; expect "chapter entry with a valid fragment passes" 0
good; printf '# Summary\n\n- [A](a.md#top)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"; expect "chapter entry with a bad fragment fails" 1 "broken fragment in SUMMARY.md: a.md#top"
good; printf '# Summary\n\nSee [x](#nope) and [y](#summary).\n\n- [A](a.md)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"; expect "bare SUMMARY fragment is checked against SUMMARY" 1 "broken fragment in SUMMARY.md: #nope"
good; printf '# Summary\n\nSee [y](#summary).\n\n- [A](a.md)\n- [R](reference/r.md)\n' > "$tmp/b/src/SUMMARY.md"; expect "valid bare SUMMARY fragment passes" 0
[ "$fails" -eq 0 ] || exit 1
