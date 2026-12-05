# Grammar file icons: glyph choices beyond the spec (T2263)

The spec's tables cover 131 languages and 23 new SVGs. The grammars at the
lane's base claim three more, and the fe-workbench guard reads every
manifest, so each needed a row. No glyph the spec proposed was swapped.

## Verse: Tabler `brand-fortnite` (a 24th SVG)

`extensions/grammars/verse` (Verse, the language of Unreal Editor for
Fortnite) landed after the spec's inventory (af408a7ee). It takes Tabler
v3.50.0's `brand-fortnite` in the code tint. Tabler has no Unreal or Epic
Games mark, and Verse is written only for Fortnite islands, so Fortnite's mark
identifies its files best. The mark is from the same pinned set and licence
as the rest, so it needs no new licence, and it's listed with them in both
THIRD_PARTY.md files.

## Less: CSS's glyph

`extensions/grammars/less` was already drawn (`less` was in the CSS row of
`ICON_EXTENSIONS` before this card), but the spec's table D omits it. It
stays CSS's `brand-css3` in the web tint, as a dialect, and the kiln-ui table
lists it with CSS as one.

## MATLAB: Objective-C's `apple`

As the spec's Known limits say, `.m` belongs to both. The kiln-ui test lists
MATLAB with Objective-C as sharing `apple`, so it doesn't count as a mark of
its own and a change to `.m` fails the test.

## The kiln-ui table

`tests::tinted_grammar_icons` lists 135 rows: the spec's 131, Less, Verse,
and table E's Pascal and pip requirements files. A row's files come from
`DEFS` and the manifests. Files a language claims that are drawn as a
project file, lock file or image (`gradlew`, `Cargo.lock`, `x.svg`,
`.npmrc`, …) are listed as such, so every file is still checked against an
exact glyph and tint.
