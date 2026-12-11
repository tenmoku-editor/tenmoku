---
task_uid: "01m9g54hqseaqbjq6cebyngmee"
task: "T2474"
rev: 3
type: "feature"
complexity: "s"
criteria:
  - id: "C1"
    text: "fe-syntax test html_go_template_sniff: .html files starting with Go template shapes ({{define \"x\"}}...{{end}}, {{range .Items}}\u003cli\u003e{{.Name}}\u003c/li\u003e{{end}}, {{- template \"base\" . -}}, {{/* note */}}) detect as gohtml when gohtml is loaded"
    required: true
    manual: false
  - id: "C2"
    text: "The same test: .html files using Angular ({{ user.name }}, *ngFor), Vue ({{ msg }}, v-if), Handlebars ({{#each}}{{/each}}, {{\u003e partial}}), Jinja/Django ({% for %}{{ x }}{% endfor %}), Mustache ({{#list}}{{/list}}) and plain HTML detect as html. By design, a Go control action (range, if, with, block) whose operand starts with a dot field, closed by {{end}}, counts as Go evidence: a non-Go page that only matches by naming its variables range/if/with and end (e.g. {{ range .length }}...{{ end }}) may detect as gohtml, and that is accepted, not a defect (lead respec, review F1)"
    required: true
    manual: false
  - id: "C3"
    text: "files.associations, a modeline and a remembered language still win over the sniff for .html; with gohtml not loaded a Go-template .html stays html and the grammar prompt offers gohtml (fe-workbench test grammar_prompt_html_file)"
    required: true
    manual: false
  - id: "C4"
    text: "The sniff stays linear: a 64 KiB row of {{ and a row of unbalanced braces each detect in under 50 ms in a release build, or by a scaling check"
    required: true
    manual: false
  - id: "C5"
    text: "cargo nextest run -p fe-syntax -p fe-workbench passes"
    required: true
    manual: false
---

# A plain .html file whose content is a Go template opens as Go HTML template (gohtml), by a content sniff like .m's and .pp's; Angular, Vue, Handlebars and Jinja pages stay HTML

## Why (USER, 12-10)

Go `html/template` files are usually plain `.html`. After the `gohtml` language lands (dependency), a `.html` file whose content is clearly a Go template should open as `gohtml` without any setting. A wrong guess is costly: Angular, Vue, Handlebars, Jinja/Django and Mustache also put `{{ }}` in `.html` files, and those must stay `html`.

## Precedent

The `.m` (Objective-C vs MATLAB) and `.pp` (Pascal vs Puppet, a3b4ecabe) content sniffs: an entry in `SNIFFED` in `crates/fe-syntax/src/detect.rs`, its sniff in `crates/fe-syntax/src/sniff.rs`, tests in `crates/fe-syntax/tests/pp_file_sniff.rs`, and the grammar prompt offering the missing grammar for a sniffed file (`crates/fe-workbench/src/grammar_prompt.rs`, `sniffed_missing_language`, test `crates/fe-workbench/src/tests/grammar_prompt_pp_file.rs`).

## Change

- `SNIFFED` gets `html`: languages `["html", "gohtml"]`, unsure keeps `html` (`Unsure::FirstElsePath`). Associations, modelines and a remembered language still rank above it (detect.rs's order is unchanged).
- The sniff (in `sniff.rs`, over the first `SNIFF_BYTES`) says `gohtml` only on Go-only shapes, e.g. `{{.Name` / `{{ .Name` / `{{$x := `, `{{end}}` / `{{- end -}}`, `{{define "`, `{{template "`, `{{block "`, `{{range `/`{{with `/`{{if ` closed by `{{end}}`, `{{/* ... */}}`, and the `{{-` / `-}}` trim markers. A bare `{{ name }}` is never enough. Choose the exact rule in the lane and document it on the function.
- If `gohtml` isn't loaded, the file stays `html` and the grammar prompt offers `gohtml`, as for `.pp`.
- Keep the sniff linear in the bytes it reads (hostile inputs: a row of 64 KiB of `{{`, unbalanced braces).

## Implementation notes

- Reused `SNIFFED`, `sniffed_missing_language`, `head` and `leading_word`, and
  the sniff tests' `support` helpers. `Sniffed` gained `plain_when_missing`,
  so a `.html` file stays `html` while `gohtml` isn't loaded.
- A trim marker alone doesn't say Go, as Jinja's `{{- x -}}` is the same.
- `grammar_prompt_html_file` uses `grammar_prompt_pp_file`'s window, offer and
  toast helpers, which need `pub(super)` there (outside the original scope).
- Follow-up (T2417 F4, outside scope): `chat_key_tests.rs:175` `Logging`
  duplicates `CountingStore` (`tests/mod.rs:618`).
