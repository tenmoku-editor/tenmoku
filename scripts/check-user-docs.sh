#!/bin/sh
# Structure check for the user docs book (docs/user). No mdbook needed.
# Usage: scripts/check-user-docs.sh [book-dir]
# Fails on: a SUMMARY entry without a file, a file under src/ (other than the
# root SUMMARY.md) missing from SUMMARY, a relative link (inline or
# reference-style) whose file does not exist, a .md page without an H1, a page
# outside reference/ without a "> Status:" line, a relative link whose
# #fragment (or bare #fragment, for the same page) names no heading anchor of
# the target page, and any relative link in SUMMARY.md that does not resolve
# (with its #fragment checked like any other). Anchors follow mdBook 0.5 and are
# computed only for the heading subset listed in the book's README.md; a fragment
# into a page with anything else fails as unsupported.
# A failing utility fails the script (exit 2), never a silent pass.
# Supported subset: inline links on one line; reference definitions, <...>
# destinations and unclosed links FAIL rather than being guessed. Fenced code
# is skipped. Indented code blocks are not recognised.
# Uses only POSIX sh, find, sed, awk, sort and test.
book=${1:-docs/user}
src=$book/src
die() { echo "check-user-docs: $*" >&2; exit 2; }
[ -f "$src/SUMMARY.md" ] || { echo "error: $src/SUMMARY.md not found"; exit 1; }

tmp=$(mktemp -d) || die "mktemp failed"
trap 'rm -rf "$tmp"' EXIT
: > "$tmp/errors"
err() { echo "$*" >> "$tmp/errors"; }

# Fence tracking: sets skip=1 for lines in or delimiting a fenced code block;
# closes only on the same character with at least the opening length.
FENCE='{
  skip = 0
  if (match($0, /^ ? ? ?(```+|~~~+)/)) {
    d = $0; sub(/^ ? ? ?/, "", d)
    c = substr(d, 1, 1); k = 0
    while (substr(d, k + 1, 1) == c) k++
    rest = substr(d, k + 1)
    if (!fence) { fence = 1; fc = c; fl = k; skip = 1 }
    else if (c == fc && k >= fl && rest ~ /^[ \t]*$/) { fence = 0; skip = 1 }
  }
  if (fence) skip = 1
}'

# count REGEX FILE: matching lines outside fenced code (``` or ~~~).
count() {
  awk -v re="$1" "$FENCE"'
    skip { next }
    $0 ~ re { n++ }
    END { print n + 0 }' "$2"
}

awk "$FENCE"'skip { next }
  /^[ ]*[-*] \[[^]]*\]\([^)]*\)/ {
    t = $0
    sub(/^[ ]*[-*] \[[^]]*\]\(/, "", t)
    sub(/\).*$/, "", t)
    sub(/#.*$/, "", t)
    print t
  }' "$src/SUMMARY.md" > "$tmp/entries" || die "awk failed on SUMMARY.md"
(cd "$src" && find . -type f) > "$tmp/found" || die "find failed"
sed 's|^\./||' "$tmp/found" > "$tmp/stripped" || die "listing sed failed"
sort "$tmp/stripped" > "$tmp/files" || die "listing sort failed"

# scan_links FILE: prints each inline link destination, or "ERR: ..." for a
# form outside the supported subset (reference definitions, <...> destinations,
# a "](" with no ")" on its line). Fenced code is skipped.
scan_links() {
  awk "$FENCE"'
    skip { next }
    {
      if ($0 ~ /^ ? ? ?\[[^]]+\]:/) { print "ERR: unsupported reference-style link definition at line " NR; next }
      line = $0
      while ((i = index(line, "](")) > 0) {
        rest = substr(line, i + 2)
        if (substr(rest, 1, 1) == "<") { print "ERR: unsupported angle-bracketed link destination at line " NR; break }
        j = index(rest, ")")
        if (j == 0) { print "ERR: link destination not closed on its line at line " NR; break }
        t = substr(rest, 1, j - 1)
        if (index(t, "(") > 0) { print "ERR: unsupported parenthesis in link destination at line " NR; break }
        sub(/[ ].*$/, "", t)
        print t
        line = substr(rest, j + 1)
      }
    }' "$1"
}

# anchors FILE: prints the heading anchor ids mdBook (0.5) generates for a page,
# one per line, or "!N" when line N holds a heading (or a construct that could
# make or hide one) outside the supported subset. It never guesses an anchor.
anchors() {
  LC_ALL=C awk "$FENCE"'
    function unsupported() { print "!" NR; exit }
    BEGIN {
      # Covered non-ASCII letters (all two bytes in UTF-8): upper/lower pairs,
      # then letters that lowercase to themselves.
      pairs = ""
      pairs = pairs "ÀàÁáÂâÃãÄäÅåÆæÇçÈèÉéÊêËëÌìÍíÎîÏï"
      pairs = pairs "ÐðÑñÒòÓóÔôÕõÖöØøÙùÚúÛûÜüÝýÞþĀāĂă"
      pairs = pairs "ĄąĆćĈĉĊċČčĎďĐđĒēĔĕĖėĘęĚěĜĝĞğĠġĢģ"
      pairs = pairs "ĤĥĦħĨĩĪīĬĭĮįĲĳĴĵĶķĹĺĻļĽľĿŀŁłŃńŅņ"
      pairs = pairs "ŇňŊŋŌōŎŏŐőŒœŔŕŖŗŘřŚśŜŝŞşŠšŢţŤťŦŧ"
      pairs = pairs "ŨũŪūŬŭŮůŰűŲųŴŵŶŷŸÿŹźŻżŽžΆάΈέΉήΊί"
      pairs = pairs "ΌόΎύΏώΑαΒβΓγΔδΕεΖζΗηΘθΙιΚκΛλΜμΝν"
      pairs = pairs "ΞξΟοΠπΡρΤτΥυΦφΧχΨψΩωΪϊΫϋЀѐЁёЂђЃѓ"
      pairs = pairs "ЄєЅѕІіЇїЈјЉљЊњЋћЌќЍѝЎўЏџАаБбВвГг"
      pairs = pairs "ДдЕеЖжЗзИиЙйКкЛлМмНнОоПпРрСсТтУу"
      pairs = pairs "ФфХхЦцЧчШшЩщЪъЫыЬьЭэЮюЯя"
      singles = ""
      singles = singles "ßàáâãäåæçèéêëìíîïðñòóôõöøùúûüýþÿ"
      singles = singles "āăąćĉċčďđēĕėęěĝğġģĥħĩīĭįıĳĵķĸĺļľ"
      singles = singles "ŀłńņňŉŋōŏőœŕŗřśŝşšţťŧũūŭůűųŵŷźżž"
      singles = singles "ſΐάέήίΰαβγδεζηθικλμνξοπρςστυφχψω"
      singles = singles "ϊϋόύώабвгдежзийклмнопрстуфхцчшщъ"
      singles = singles "ыьэюяѐёђѓєѕіїјљњћќѝўџ"
      for (i = 1; i < length(pairs); i += 4) {
        lo = substr(pairs, i + 2, 2); low[substr(pairs, i, 2)] = lo; low[lo] = lo
      }
      for (i = 1; i < length(singles); i += 2) { lo = substr(singles, i, 2); low[lo] = lo }
      # Covered punctuation, dropped from anchors.
      ascii = ".,:;!?\047\"()/+=*#%$@^|~>"
      split("– — ‘ ’ “ ” …", wide, " ")
      for (i in wide) dropped[wide[i]] = 1
    }
    { opener = (fence && !was); was = fence }
    /\r|\357\273\277/ { unsupported() }
    # A fence is read only at the start of a line.
    opener && ($0 ~ /^ / || $0 ~ /^```+[^`]*`/) { unsupported() }
    skip { text = 0; next }
    {
      # s: the line without indentation, block quote and list markers.
      s = $0
      do { sub(/^[ \t]+/, "", s) } while (sub(/^>/, "", s) || sub(/^([-*+]|[0-9]+[.)])[ \t]+/, "", s))
      q = $0; sub(/^[ \t>]+/, "", q)
      # Setext heading, HTML, definition list, nested or indented fence.
      if (text && $0 ~ /^[ \t>]*(=+|-+)[ \t]*$/) unsupported()
      if (s ~ /^</ || q ~ /^:([ \t]|$)/ || s ~ /^(```|~~~)/) unsupported()
      text = (q != "")
    }
    !/^#+([ \t]|$)/ {
      # A heading in a block quote or list, or an indented one.
      if (match(s, /^#+/) && RLENGTH <= 6 && substr(s, RLENGTH + 1) ~ /^([ \t]|$)/) unsupported()
      next
    }
    {
      match($0, /^#+/); if (RLENGTH > 6) next
      t = substr($0, RLENGTH + 1); text = 0
      sub(/^ +/, "", t); sub(/ +$/, "", t)
      if (t ~ /^#+$/) t = ""
      sub(/ +#+$/, "", t)
      if (t == "") unsupported()
      id = ""; kinds = ""; code = 0; prev = ""
      for (i = 1; i <= length(t); i += len) {
        c = substr(t, i, 1); len = 1; kind = "p"
        # A code span: its backticks are not text, and what is inside is
        # literal (no emphasis, no smart punctuation). Only single-backtick
        # delimiters with no space just inside them are computed.
        if (c == "`") {
          if (substr(t, i + 1, 1) == "`") unsupported()
          if (substr(t, code ? i - 1 : i + 1, 1) == " ") unsupported()
          code = !code; prev = ""; kinds = kinds "p"
          continue
        }
        # "--" may become a dash under smart punctuation.
        if (!code && c == "-" && prev == "-") unsupported()
        prev = c
        if (c ~ /^[A-Za-z0-9]$/) { id = id tolower(c); kind = "a" }
        else if (c == "_") { id = id c; kind = code ? "a" : "_" }
        else if (c == "-") id = id c
        else if (c == " ") id = id "-"
        # In a code span all ASCII punctuation is literal text, so dropped.
        else if (code && c ~ /^[!-~]$/) { }
        else if (index(ascii, c) == 0) {
          len = (c ~ /^[\300-\337]/) ? 2 : 3
          c = substr(t, i, len)
          if (c in low) { id = id low[c]; kind = "a" }
          else if (!(c in dropped)) unsupported()
        }
        kinds = kinds kind
      }
      if (code) unsupported()
      # Only an underscore inside a word is literal text; others may be emphasis.
      if (kinds ~ /(^|[^a_])_/ || kinds ~ /_([^a_]|$)/) unsupported()
      n = seen[id]++
      if (n > 0) id = id "-" n
      # A numbered duplicate that collides differs between mdBook versions.
      if (id == "" || (id in used)) unsupported()
      used[id] = 1
      print id
    }' "$1"
}

# check_fragment PAGE LINK TARGET: LINK's #fragment must be an anchor of TARGET.
check_fragment() {
  case $2 in *#*) frag=${2#*#} ;; *) return 0 ;; esac
  [ -f "$3" ] || return 0
  case $3 in *.md) ;; *) return 0 ;; esac
  # An empty fragment names no heading.
  [ -n "$frag" ] || { err "broken fragment in $1: $2"; return 0; }
  anchors "$3" > "$tmp/anch" || die "awk failed on $3"
  bad=$(awk '/^!/ { print substr($0, 2) }' "$tmp/anch") || die "awk failed"
  if [ -n "$bad" ]; then
    err "unsupported heading for the fragment check in $1: $2 (line $bad of the target)"
    return 0
  fi
  grep -Fxq -e "$frag" "$tmp/anch"; rc=$?
  [ "$rc" -le 1 ] || die "grep failed"
  [ "$rc" -eq 0 ] || err "broken fragment in $1: $2"
  return 0
}

# SUMMARY.md must use only supported link forms.
scan_links "$src/SUMMARY.md" > "$tmp/slinks" || die "awk failed on SUMMARY.md"

# Every list line in SUMMARY.md must be "- [Title](path)" (marker - or *, one space).
awk "$FENCE"'skip { next }
  /^[ ]*[-*+]/ && $0 !~ /^[ ]*[-*] \[[^]]*\]\([^)]*\)/ { print "ERR: unsupported SUMMARY list entry at line " NR }' "$src/SUMMARY.md" >> "$tmp/slinks" || die "awk failed on SUMMARY.md"

while IFS= read -r l; do
  case $l in ERR:*) err "SUMMARY.md: ${l#ERR: }" ;; esac
done < "$tmp/slinks"

while IFS= read -r l; do
  case $l in
    ERR:*|''|http://*|https://*|mailto:*|*://*) continue ;;
  esac
  p=${l%%#*}
  if [ -n "$p" ]; then
    [ -e "$src/$p" ] || { err "broken link in SUMMARY.md: $l"; continue; }
    target=$src/$p
  else
    target=$src/SUMMARY.md
  fi
  check_fragment SUMMARY.md "$l" "$target"
done < "$tmp/slinks"

while IFS= read -r e; do
  [ -f "$src/$e" ] || err "SUMMARY entry has no file: $e"
done < "$tmp/entries"

while IFS= read -r f; do
  [ "$f" = SUMMARY.md ] && continue
  n=$(awk -v f="$f" '$0 == f { n++ } END { print n + 0 }' "$tmp/entries") || die "awk failed"
  [ "$n" -gt 0 ] || err "file not in SUMMARY: $f"
  case $f in *.md) ;; *) continue ;; esac
  n=$(count '^# ' "$src/$f") || die "awk failed"
  [ "$n" -gt 0 ] || err "no H1: $f"
  case $f in
    reference/*) ;;
    *) n=$(count '^> Status:' "$src/$f") || die "awk failed"
       [ "$n" -gt 0 ] || err "no Status line: $f" ;;
  esac
  scan_links "$src/$f" > "$tmp/links" || die "awk failed on $f"
  dir=$(dirname "$src/$f") || die "dirname failed"
  while IFS= read -r l; do
    case $l in
      ERR:*) err "$f: ${l#ERR: }"; continue ;;
      ''|http://*|https://*|mailto:*|*://*) continue ;;
    esac
    p=${l%%#*}
    case $l in *#*) frag=${l#*#} ;; *) frag= ;; esac
    if [ -n "$p" ]; then
      [ -e "$dir/$p" ] || { err "broken link in $f: $l"; continue; }
      target=$dir/$p
    else
      target=$src/$f
    fi
    check_fragment "$f" "$l" "$target"
  done < "$tmp/links"
done < "$tmp/files"

if [ -s "$tmp/errors" ]; then
  cat "$tmp/errors"
  exit 1
fi
echo "user docs structure ok"
