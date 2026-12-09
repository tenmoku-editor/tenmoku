# Colour-distinction audit over every grammar golden (T2118)

`crates/fe-config/tests/grammar_colour_distinction.rs`,
`every_grammar_golden_tells_its_roles_apart`, reads every built-in golden
(`crates/fe-syntax/tests/golden/*.golden`) and every first-party wasm grammar's
(`extensions/grammars/*/test/*.golden`) with its sample. In each of Yohen,
Hakuji, Tenmoku Dark, Tenmoku Light and Tenmoku Ember it resolves each
token's capture to a colour as the editor does (`Highlight::from_capture`,
then `fe_syntax::resolve_theme` over `EditorPalette::for_theme`'s syntax
list, else the editor's foreground), and flags two tokens that follow each
other in the golden on one row, with only spaces or tabs between them, whose
roles differ but whose colours are equal. Yohen and Hakuji fail the test;
the Tenmoku themes are printed only.

## Decisions

1. **Roles.** `ROLES` in the test groups captures by the Syntax table row they
   come from. Beyond the card's list: constructors and modules are Type
   (Seiji, as the theme draws them); `string.special` (symbols and atoms) is
   Key; escapes and format placeholders are Number, constant (Peach bloom,
   constants inside a string); labels are Key; `embedded` and builtin
   variables are Variable; Markdown's and doc comments' `markup.*` is one
   "prose" role, which has no row.
2. **Whitespace-only tokens are skipped.** A grammar that captures an indent
   (Markdown's nested-list `punctuation.special "  "`, an Elixir
   `string.special " "`) draws nothing, so it neither clashes nor parts its
   neighbours.
3. **Operators and punctuation share Iron on purpose.** They were 827 of
   Yohen's and Hakuji's 917 findings under the first grouping. Both themes
   set `operator` and `punctuation` to Iron explicitly, the design's quiet
   scaffolding. The pair is allowed, and the Syntax table now has an Operator
   row saying so, rather than introducing a new glaze across every language.
4. **`variable.builtin` is ink, not the keyword's Jun.** `return self`,
   `mut self`, `typeof window`, `set number` (Vim options), HCL's `${var`
   and Make's `$@` read as two keywords. Ink follows the Variable row; a
   sweep over Peach bloom, Lapis, Seiji and Ame found each of them clashing
   with neighbouring numbers, constants or functions (nginx `use epoll`, Vim
   `ts=4 shiftwidth`).
5. **`string.special` is Lapis, not Seiji.** It is mostly symbols and atoms
   (Elixir `name:` and `:ok`, Erlang, Ruby, Lisp `:inventory`), which name a
   value as a key does, and Seiji put them beside types, modules and tags
   (XML `shelf EMPTY`, Perl `constant PI`, wat `$lanes "lane"`). Peach bloom
   clashed with the numbers after Elixir's `count: 5`; Oribe made `name: "Ada"`
   one run of string colour.
6. **Two grammars captured the wrong thing.** ssh_config's `Host` and `Match`
   were `@module` (Seiji) beside their host patterns' `@tag` (Seiji); they are
   `@keyword`, as the other directives are. LaTeX's `\and` in an author list
   was a command's `@function` (Ame) between author names in
   `@markup.heading` (Ame); it is `@punctuation.delimiter`. Both goldens were
   regenerated with `UPDATE_GOLDEN=1 scripts/build-grammar-wasm.sh`.
7. **One pair left for T2461.** A fenced or raw block's injected code keeps
   the block's `markup.raw` (Oribe, the string colour) over the gaps its
   grammar leaves uncaptured, so Typst's ```` ```python print("hello") ```` draws
   `("hello")` in one colour. Markdown keeps that raw capture on purpose (a
   fence in a language we lack still stands out), so the fix belongs in the
   highlighter, not a theme: allowed in the test, naming T2461.

## Findings per theme

Counted with the final test (its roles and allow-list) at the base commit
(8f59a1ea4) and after this card. Under the first draft's grouping, before
decisions 1 to 3, Yohen and Hakuji had 917 each, Tenmoku Dark and Light 241
each, and Ember 52.

| Theme | Before | After |
| --- | --- | --- |
| Yohen | 77 | 0 |
| Hakuji | 77 | 0 |
| Tenmoku Dark | 193 | 193 |
| Tenmoku Light | 193 | 193 |
| Tenmoku Ember | 12 | 12 |

Yohen's 77 before, by pair (Hakuji's are the same tokens):

| Pair | Count | Fixed by |
| --- | --- | --- |
| keyword / variable.builtin | 41 | 4 |
| punctuation.special / variable.builtin (either order) | 20 | 4 |
| module, type or tag / string.special (either order) | 11 | 5 |
| module / tag (ssh_config `Host bastion`) | 2 | 6 |
| markup.link.url / string.special (http `HTTP/1.1`) | 1 | 5 |
| markup.heading / function (LaTeX `\and`) | 2 | 6 |

The Tenmoku themes aren't changed here. Their findings, by pair:

| Pair | Dark | Light | Ember | Colour (Dark / Light / Ember) |
| --- | --- | --- | --- | --- |
| operator / string.special | 99 | 99 | | `#56b6c2` / `#0184bc` |
| operator / escape | 25 | 25 | | `#56b6c2` / `#0184bc` |
| string.special / escape | 11 | 11 | 11 | `#56b6c2` / `#0184bc` / `#8fb5a8` |
| punctuation.special / string.special | 13 | 13 | | `#56b6c2` / `#0184bc` |
| punctuation.special / escape | 4 | 4 | | `#56b6c2` / `#0184bc` |
| operator / function.macro | 6 | 6 | | `#56b6c2` / `#0184bc` |
| tag / property | 11 | 11 | | `#e06c75` / `#e45649` |
| property / variable.parameter | 1 | 1 | | `#e06c75` / `#e45649` |
| markup.heading / tag | 1 | 1 | | `#e06c75` / `#e45649` |
| attribute / number, constant | 20 | 20 | | `#d19a66` / `#986801` |
| markup.link.url / string.special | 1 | 1 | 1 | `#56b6c2` / `#0184bc` / `#8fb5a8` |
| markup.link.url / operator | 1 | 1 | | `#56b6c2` / `#0184bc` |

Tenmoku Dark and Light are One Dark/One Light-style palettes whose cyan
covers operators, escapes and special strings, and whose red covers tags
and properties; Ember's sage covers escapes and special strings. Ports such
as Monokai and the VS Code themes share colours upstream and were skipped.

<details>
<summary>Every Tenmoku finding, as the test prints it</summary>

```
tenmoku-dark crates/fe-syntax/tests/golden/csharp.cs.golden:30 string.special "a" / operator "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/csharp.cs.golden:30 operator "-" / string.special "z" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/csharp.cs.golden:30 escape "\\d" / operator "+" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/gitattributes.golden:8 string.special "a" / operator "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/gitattributes.golden:8 operator "-" / string.special "z" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/gitrebase.golden:6 attribute "fixup" / constant.builtin "6f7a8b9" = #d19a66
tenmoku-dark crates/fe-syntax/tests/golden/go.go.golden:18 string.special "a" / operator "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/go.go.golden:18 operator "-" / string.special "z" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/go.go.golden:18 operator "+" / string.special "/" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/go.go.golden:18 string.special "/" / escape "\\d" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/go.go.golden:18 escape "\\d" / operator "+" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/java.java.golden:41 string.special "warn" / operator "|" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/java.java.golden:41 operator "|" / string.special "error" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/java.java.golden:41 string.special "error" / operator "+" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/javascript.js.golden:70 operator "/" / string.special "Mac" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/javascript.js.golden:70 string.special "Mac" / operator "|" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/javascript.js.golden:70 operator "|" / string.special "iPhone" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/javascript.js.golden:70 string.special "iPhone" / operator "/" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/php.php.golden:97 string.special "a" / operator "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/php.php.golden:97 operator "-" / string.special "z" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/python.py.golden:11 string.special "A" / operator "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/python.py.golden:11 operator "-" / string.special "Za" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/python.py.golden:11 string.special "Za" / operator "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/python.py.golden:11 operator "-" / string.special "z'" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:63 operator "=" / string.special "/" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:63 string.special "/" / escape "\\A" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:63 string.special "A" / operator "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:63 operator "-" / string.special "Z" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:63 operator "{3}" / string.special "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:63 string.special "-" / escape "\\d" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:63 escape "\\d" / operator "+" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:63 operator "+" / escape "\\z" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:63 escape "\\z" / string.special "/" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:85 string.special "/" / escape "\\A" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:85 string.special "A" / operator "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:85 operator "-" / string.special "Z" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:85 operator "+" / string.special "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:85 string.special "-" / escape "\\d" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:85 escape "\\d" / operator "+" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:85 operator "+" / escape "\\z" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:85 escape "\\z" / string.special "/i" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:86 string.special "%r{a" / operator "|" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/ruby.rb.golden:86 operator "|" / string.special "b}" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/rust.rs.golden:89 escape "\\w" / operator "+" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/rust.rs.golden:89 string.special "-" / escape "\\w" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/rust.rs.golden:89 escape "\\w" / operator "+" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/rust.rs.golden:91 operator "=>" / function.macro "gap!" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/rust.rs.golden:92 operator "=>" / function.macro "gap!" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/sql.sql.golden:7 attribute "DEFAULT" / constant.builtin "TRUE" = #d19a66
tenmoku-dark crates/fe-syntax/tests/golden/sql.sql.golden:14 attribute "DEFAULT" / number "0.00" = #d19a66
tenmoku-dark crates/fe-syntax/tests/golden/toml.toml.golden:44 operator "=" / string.special "2026-10-03T09:30:00Z" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/toml.toml.golden:45 operator "=" / string.special "1979-05-27" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/toml.toml.golden:46 operator "=" / string.special "07:32:00" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/tsx.tsx.golden:62 operator "^" / escape "\\w" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/tsx.tsx.golden:62 escape "\\w" / string.special "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/tsx.tsx.golden:62 operator "+/" / string.special "g" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/typescript.ts.golden:71 string.special "a" / operator "-" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/typescript.ts.golden:71 operator "-" / string.special "z_" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/typescript.ts.golden:71 escape "\\w" / operator "*" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/typescript.ts.golden:71 operator "/" / string.special "i" = #56b6c2
tenmoku-dark crates/fe-syntax/tests/golden/xml.xml.golden:9 tag "book" / property "id" = #e06c75
tenmoku-dark crates/fe-syntax/tests/golden/xml.xml.golden:13 tag "catalog" / property "version" = #e06c75
tenmoku-dark extensions/grammars/ada/test/sample.adb.golden:17 attribute " Pre => Dx < " / number "1_000" = #d19a66
tenmoku-dark extensions/grammars/angular/test/sample.component.html.golden:6 tag "input" / property "#search" = #e06c75
tenmoku-dark extensions/grammars/angular/test/sample.component.html.golden:52 tag "ng-template" / property "#noNotes" = #e06c75
tenmoku-dark extensions/grammars/angular/test/sample.component.html.golden:57 tag "ng-template" / property "#footer" = #e06c75
tenmoku-dark extensions/grammars/astro/test/sample.astro.golden:75 property "posts" / tag "h1" = #e06c75
tenmoku-dark extensions/grammars/awk/test/sample.awk.golden:27 operator "~" / string.special "/^5" = #56b6c2
tenmoku-dark extensions/grammars/batch/test/sample.bat.golden:31 operator ">" / string.special "\"%TEMP%\\list.txt\"" = #56b6c2
tenmoku-dark extensions/grammars/batch/test/sample.bat.golden:31 string.special "\"%TEMP%\\list.txt\"" / operator "2>&1" = #56b6c2
tenmoku-dark extensions/grammars/batch/test/sample.bat.golden:32 operator ">" / string.special "empty.log" = #56b6c2
tenmoku-dark extensions/grammars/batch/test/sample.bat.golden:33 operator ">>" / string.special "build.log" = #56b6c2
tenmoku-dark extensions/grammars/clojure/test/sample.clj.golden:8 function.macro "def" / operator "^" = #56b6c2
tenmoku-dark extensions/grammars/clojure/test/sample.clj.golden:34 function.macro "when-not" / operator "~" = #56b6c2
tenmoku-dark extensions/grammars/clojure/test/sample.clj.golden:50 operator "#" / string.special "\"^[A-Z]\"" = #56b6c2
tenmoku-dark extensions/grammars/cmake/test/sample.cmake.golden:11 punctuation.special "}" / escape "\\\"\\n\\t" = #56b6c2
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:32 attribute "@max" / number "1_000" = #d19a66
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:33 attribute "@mask" / number "0xFF_FF" = #d19a66
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:34 attribute "@ratio" / number "3.14e-2" = #d19a66
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:41 attribute "@impl" / constant "true" = #d19a66
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:44 attribute "@impl" / constant "true" = #d19a66
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:51 punctuation.special "}" / escape "\\n\\t" = #56b6c2
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:54 string.special ":error" / operator "->" = #56b6c2
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:82 escape "\\d" / operator "+" = #56b6c2
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:82 operator "+" / string.special "-" = #56b6c2
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:82 string.special "a" / operator "-" = #56b6c2
tenmoku-dark extensions/grammars/elixir/test/sample.ex.golden:82 operator "-" / string.special "z" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:20 operator "|" / string.special "ignore" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:20 string.special "ignore" / operator "|" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:49 operator "->" / string.special "zero" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:50 operator "->" / string.special "negative" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:51 operator "->" / string.special "positive" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:58 operator "/" / string.special "big" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:64 operator "->" / string.special "ok" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:65 operator "->" / string.special "timeout" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:70 string.special "error" / operator ":" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:70 operator ":" / string.special "badarg" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:70 string.special "badarg" / operator "->" = #56b6c2
tenmoku-dark extensions/grammars/erlang/test/sample.erl.golden:71 operator "->" / string.special "ok" = #56b6c2
tenmoku-dark extensions/grammars/gdscript/test/sample.gd.golden:20 operator "=" / string.special "$Visuals/Sprite" = #56b6c2
tenmoku-dark extensions/grammars/gdscript/test/sample.gd.golden:21 operator "=" / string.special "%HealthLabel" = #56b6c2
tenmoku-dark extensions/grammars/gdscript/test/sample.gd.golden:87 operator "=" / string.special "^\"Visuals/Sprite\"" = #56b6c2
tenmoku-dark extensions/grammars/gomod/test/sample.mod.golden:38 operator "=>" / string.special "../local" = #56b6c2
tenmoku-dark extensions/grammars/gomod/test/sample.mod.golden:42 operator "=>" / string.special "./third_party/vendored" = #56b6c2
tenmoku-dark extensions/grammars/gosum/test/sample.sum.golden:1 number "v1.4.0" / attribute "h1" = #d19a66
tenmoku-dark extensions/grammars/gosum/test/sample.sum.golden:3 number "v2.3.1+incompatible" / attribute "h1" = #d19a66
tenmoku-dark extensions/grammars/gosum/test/sample.sum.golden:5 number "v0.0.0-20240719175910-8a7402abbf56" / attribute "h1" = #d19a66
tenmoku-dark extensions/grammars/gosum/test/sample.sum.golden:7 number "v0.10.0" / attribute "h1" = #d19a66
tenmoku-dark extensions/grammars/gosum/test/sample.sum.golden:9 number "v0.29.0-rc.1" / attribute "h1" = #d19a66
tenmoku-dark extensions/grammars/gosum/test/sample.sum.golden:11 number "v1.0.0-20201130134442-10cb98267c6c" / attribute "h1" = #d19a66
tenmoku-dark extensions/grammars/gowork/test/sample.work.golden:12 operator "=>" / string.special "../local" = #56b6c2
tenmoku-dark extensions/grammars/gowork/test/sample.work.golden:16 operator "=>" / string.special "./exp" = #56b6c2
tenmoku-dark extensions/grammars/heex/test/sample.heex.golden:36 string.special "~p\"/posts/" / punctuation.special "#{" = #56b6c2
tenmoku-dark extensions/grammars/heex/test/sample.heex.golden:36 punctuation.special "}" / string.special "\"" = #56b6c2
tenmoku-dark extensions/grammars/http/test/sample.http.golden:12 markup.link.url "/v1/users" / operator "?" = #56b6c2
tenmoku-dark extensions/grammars/http/test/sample.http.golden:14 operator "#" / string.special "results" = #56b6c2
tenmoku-dark extensions/grammars/http/test/sample.http.golden:28 markup.link.url "/v1/users" / string.special "HTTP/1.1" = #56b6c2
tenmoku-dark extensions/grammars/http/test/sample.http.golden:39 punctuation.special ">> " / string.special "./responses/created.json" = #56b6c2
tenmoku-dark extensions/grammars/http/test/sample.http.golden:51 punctuation.special ">>! " / string.special "./responses/updated.xml" = #56b6c2
tenmoku-dark extensions/grammars/http/test/sample.http.golden:83 punctuation.special ">" / string.special "./scripts/save-token.js" = #56b6c2
tenmoku-dark extensions/grammars/http/test/sample.http.golden:98 punctuation.special "<" / string.special "./data/report.csv" = #56b6c2
tenmoku-dark extensions/grammars/http/test/sample.http.golden:103 punctuation.special "<" / string.special "./scripts/sign.js" = #56b6c2
tenmoku-dark extensions/grammars/http/test/sample.http.golden:107 punctuation.special "<" / string.special "./bodies/settings.json" = #56b6c2
tenmoku-dark extensions/grammars/julia/test/sample.jl.golden:36 punctuation.special "." / string.special ":" = #56b6c2
tenmoku-dark extensions/grammars/julia/test/sample.jl.golden:36 string.special ":" / operator "+" = #56b6c2
tenmoku-dark extensions/grammars/julia/test/sample.jl.golden:85 string.special ":a" / operator "=>" = #56b6c2
tenmoku-dark extensions/grammars/julia/test/sample.jl.golden:85 string.special ":b" / operator "=>" = #56b6c2
tenmoku-dark extensions/grammars/julia/test/sample.jl.golden:88 operator "=" / string.special "`" = #56b6c2
tenmoku-dark extensions/grammars/julia/test/sample.jl.golden:89 operator "=" / function.macro "md" = #56b6c2
tenmoku-dark extensions/grammars/julia/test/sample.jl.golden:94 escape "\\d" / operator "+" = #56b6c2
tenmoku-dark extensions/grammars/lean/test/sample.lean.golden:49 property "add" / variable.parameter "p" = #e06c75
tenmoku-dark extensions/grammars/less/test/sample.less.golden:54 tag "&" / property "-label" = #e06c75
tenmoku-dark extensions/grammars/luau/test/sample.luau.golden:85 punctuation.special "}" / escape "\\n" = #56b6c2
tenmoku-dark extensions/grammars/nginx/test/sample.conf.golden:53 operator "=" / string.special "/404.html " = #56b6c2
tenmoku-dark extensions/grammars/nginx/test/sample.conf.golden:57 operator "~*" / string.special "\\.(jpg|jpeg|gif|png)$ " = #56b6c2
tenmoku-dark extensions/grammars/nu/test/sample.nu.golden:67 escape "\\s" / operator "+" = #56b6c2
tenmoku-dark extensions/grammars/nu/test/sample.nu.golden:67 escape "\\w" / operator "+" = #56b6c2
tenmoku-dark extensions/grammars/nu/test/sample.nu.golden:72 string.special "A" / operator "-" = #56b6c2
tenmoku-dark extensions/grammars/nu/test/sample.nu.golden:72 operator "-" / string.special "Z" = #56b6c2
tenmoku-dark extensions/grammars/nu/test/sample.nu.golden:72 string.special ":" / escape "\\\\\\w" = #56b6c2
tenmoku-dark extensions/grammars/nu/test/sample.nu.golden:72 escape "\\\\\\w" / operator "+" = #56b6c2
tenmoku-dark extensions/grammars/nu/test/sample.nu.golden:73 attribute "n" / number "5" = #d19a66
tenmoku-dark extensions/grammars/ocaml/test/sample.ml.golden:74 string.special "%g" / escape "\\n" = #56b6c2
tenmoku-dark extensions/grammars/properties/test/sample.properties.golden:20 operator "=" / escape "\\u3053\\u3093\\u306b\\u3061\\u306f" = #56b6c2
tenmoku-dark extensions/grammars/properties/test/sample.properties.golden:31 punctuation.special "${" / string.special "vault" = #56b6c2
tenmoku-dark extensions/grammars/properties/test/sample.properties.golden:31 string.special "vault" / punctuation.special "::" = #56b6c2
tenmoku-dark extensions/grammars/properties/test/sample.properties.golden:32 punctuation.special "${" / string.special "env" = #56b6c2
tenmoku-dark extensions/grammars/properties/test/sample.properties.golden:32 string.special "env" / punctuation.special "::" = #56b6c2
tenmoku-dark extensions/grammars/proto/test/sample.proto.golden:2 operator "=" / string.special "\"proto3\"" = #56b6c2
tenmoku-dark extensions/grammars/puppet/test/sample.pp.golden:24 punctuation.special "}" / escape "\\n" = #56b6c2
tenmoku-dark extensions/grammars/scss/test/sample.scss.golden:64 tag "&" / property "__title" = #e06c75
tenmoku-dark extensions/grammars/solidity/test/sample.sol.golden:2 operator " ^" / string.special "0.8.20" = #56b6c2
tenmoku-dark extensions/grammars/ssh_config/test/sample.ssh_config.golden:7 string.special "??" / operator "!" = #56b6c2
tenmoku-dark extensions/grammars/ssh_config/test/sample.ssh_config.golden:60 operator "+" / string.special "ssh-ed25519" = #56b6c2
tenmoku-dark extensions/grammars/starlark/test/sample.bzl.golden:72 string.special "a" / operator "-" = #56b6c2
tenmoku-dark extensions/grammars/starlark/test/sample.bzl.golden:72 operator "-" / string.special "z" = #56b6c2
tenmoku-dark extensions/grammars/starlark/test/sample.bzl.golden:72 operator "+" / escape "\\d" = #56b6c2
tenmoku-dark extensions/grammars/starlark/test/sample.bzl.golden:72 escape "\\d" / operator "*" = #56b6c2
tenmoku-dark extensions/grammars/svelte/test/sample.svelte.golden:58 string.special "a" / operator "-" = #56b6c2
tenmoku-dark extensions/grammars/svelte/test/sample.svelte.golden:58 operator "-" / string.special "z" = #56b6c2
tenmoku-dark extensions/grammars/svelte/test/sample.svelte.golden:58 operator "+" / escape "\\d" = #56b6c2
tenmoku-dark extensions/grammars/svelte/test/sample.svelte.golden:58 escape "\\d" / operator "*" = #56b6c2
tenmoku-dark extensions/grammars/svelte/test/sample.svelte.golden:102 property "done" / tag "span" = #e06c75
tenmoku-dark extensions/grammars/terraform/test/sample.tf.golden:65 operator "=" / string.special "<<-EOT" = #56b6c2
tenmoku-dark extensions/grammars/typst/test/sample.typ.golden:36 markup.heading "= Introduction " / tag "<intro>" = #e06c75
tenmoku-dark extensions/grammars/vbnet/test/sample.vb.golden:74 operator "=" / string.special "#1/15/2024#" = #56b6c2
tenmoku-dark extensions/grammars/vbscript/test/sample.vbs.golden:10 operator "=" / string.special "#1/1/2000#" = #56b6c2
tenmoku-dark extensions/grammars/verse/test/sample.verse.golden:6 constant "MaxRounds" / attribute "<public>" = #d19a66
tenmoku-dark extensions/grammars/verse/test/sample.verse.golden:19 constant "bonus" / attribute "<public>" = #d19a66
tenmoku-dark extensions/grammars/verse/test/sample.verse.golden:47 operator " =" / function.macro "button_device" = #56b6c2
tenmoku-dark extensions/grammars/verse/test/sample.verse.golden:52 constant "RoundCount" / attribute "<public>" = #d19a66
tenmoku-dark extensions/grammars/verse/test/sample.verse.golden:54 constant "Score" / attribute "<private>" = #d19a66
tenmoku-dark extensions/grammars/vue/test/sample.vue.golden:12 string.special "a" / operator "-" = #56b6c2
tenmoku-dark extensions/grammars/vue/test/sample.vue.golden:12 operator "-" / string.special "z" = #56b6c2
tenmoku-dark extensions/grammars/vue/test/sample.vue.golden:12 operator "+" / escape "\\d" = #56b6c2
tenmoku-dark extensions/grammars/vue/test/sample.vue.golden:12 escape "\\d" / operator "*" = #56b6c2
tenmoku-dark extensions/grammars/vue/test/sample.vue.golden:85 property "todo" / tag "li" = #e06c75
tenmoku-dark extensions/grammars/vue/test/sample.vue.golden:90 property "done" / tag "h1" = #e06c75
tenmoku-dark extensions/grammars/wit/test/sample.wit.golden:92 operator "=" / string.special "1.1.0" = #56b6c2
tenmoku-dark extensions/grammars/wit/test/sample.wit.golden:110 operator "=" / string.special "1.0.0" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:7 string.special "square" / operator "::" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:7 operator "::" / string.special "usage" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:7 string.special "usage" / operator "=" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:8 string.special "scale" / operator "::" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:8 operator "::" / string.special "negative" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:8 string.special "negative" / operator "=" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:15 string.special "scale" / operator "::" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:15 operator "::" / string.special "negative" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:25 operator "=" / escape "\\[Alpha]" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:25 escape "\\[Alpha]" / operator "+" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:27 operator "=" / escape "\\[LeftAngleBracket]" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:60 operator "<<" / string.special "Developer`" = #56b6c2
tenmoku-dark extensions/grammars/wolfram/test/sample.wl.golden:62 operator "=[" / string.special "population of France" = #56b6c2
tenmoku-light crates/fe-syntax/tests/golden/csharp.cs.golden:30 string.special "a" / operator "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/csharp.cs.golden:30 operator "-" / string.special "z" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/csharp.cs.golden:30 escape "\\d" / operator "+" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/gitattributes.golden:8 string.special "a" / operator "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/gitattributes.golden:8 operator "-" / string.special "z" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/gitrebase.golden:6 attribute "fixup" / constant.builtin "6f7a8b9" = #986801
tenmoku-light crates/fe-syntax/tests/golden/go.go.golden:18 string.special "a" / operator "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/go.go.golden:18 operator "-" / string.special "z" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/go.go.golden:18 operator "+" / string.special "/" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/go.go.golden:18 string.special "/" / escape "\\d" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/go.go.golden:18 escape "\\d" / operator "+" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/java.java.golden:41 string.special "warn" / operator "|" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/java.java.golden:41 operator "|" / string.special "error" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/java.java.golden:41 string.special "error" / operator "+" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/javascript.js.golden:70 operator "/" / string.special "Mac" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/javascript.js.golden:70 string.special "Mac" / operator "|" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/javascript.js.golden:70 operator "|" / string.special "iPhone" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/javascript.js.golden:70 string.special "iPhone" / operator "/" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/php.php.golden:97 string.special "a" / operator "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/php.php.golden:97 operator "-" / string.special "z" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/python.py.golden:11 string.special "A" / operator "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/python.py.golden:11 operator "-" / string.special "Za" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/python.py.golden:11 string.special "Za" / operator "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/python.py.golden:11 operator "-" / string.special "z'" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:63 operator "=" / string.special "/" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:63 string.special "/" / escape "\\A" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:63 string.special "A" / operator "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:63 operator "-" / string.special "Z" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:63 operator "{3}" / string.special "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:63 string.special "-" / escape "\\d" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:63 escape "\\d" / operator "+" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:63 operator "+" / escape "\\z" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:63 escape "\\z" / string.special "/" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:85 string.special "/" / escape "\\A" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:85 string.special "A" / operator "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:85 operator "-" / string.special "Z" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:85 operator "+" / string.special "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:85 string.special "-" / escape "\\d" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:85 escape "\\d" / operator "+" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:85 operator "+" / escape "\\z" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:85 escape "\\z" / string.special "/i" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:86 string.special "%r{a" / operator "|" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/ruby.rb.golden:86 operator "|" / string.special "b}" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/rust.rs.golden:89 escape "\\w" / operator "+" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/rust.rs.golden:89 string.special "-" / escape "\\w" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/rust.rs.golden:89 escape "\\w" / operator "+" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/rust.rs.golden:91 operator "=>" / function.macro "gap!" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/rust.rs.golden:92 operator "=>" / function.macro "gap!" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/sql.sql.golden:7 attribute "DEFAULT" / constant.builtin "TRUE" = #986801
tenmoku-light crates/fe-syntax/tests/golden/sql.sql.golden:14 attribute "DEFAULT" / number "0.00" = #986801
tenmoku-light crates/fe-syntax/tests/golden/toml.toml.golden:44 operator "=" / string.special "2026-10-03T09:30:00Z" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/toml.toml.golden:45 operator "=" / string.special "1979-05-27" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/toml.toml.golden:46 operator "=" / string.special "07:32:00" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/tsx.tsx.golden:62 operator "^" / escape "\\w" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/tsx.tsx.golden:62 escape "\\w" / string.special "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/tsx.tsx.golden:62 operator "+/" / string.special "g" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/typescript.ts.golden:71 string.special "a" / operator "-" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/typescript.ts.golden:71 operator "-" / string.special "z_" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/typescript.ts.golden:71 escape "\\w" / operator "*" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/typescript.ts.golden:71 operator "/" / string.special "i" = #0184bc
tenmoku-light crates/fe-syntax/tests/golden/xml.xml.golden:9 tag "book" / property "id" = #e45649
tenmoku-light crates/fe-syntax/tests/golden/xml.xml.golden:13 tag "catalog" / property "version" = #e45649
tenmoku-light extensions/grammars/ada/test/sample.adb.golden:17 attribute " Pre => Dx < " / number "1_000" = #986801
tenmoku-light extensions/grammars/angular/test/sample.component.html.golden:6 tag "input" / property "#search" = #e45649
tenmoku-light extensions/grammars/angular/test/sample.component.html.golden:52 tag "ng-template" / property "#noNotes" = #e45649
tenmoku-light extensions/grammars/angular/test/sample.component.html.golden:57 tag "ng-template" / property "#footer" = #e45649
tenmoku-light extensions/grammars/astro/test/sample.astro.golden:75 property "posts" / tag "h1" = #e45649
tenmoku-light extensions/grammars/awk/test/sample.awk.golden:27 operator "~" / string.special "/^5" = #0184bc
tenmoku-light extensions/grammars/batch/test/sample.bat.golden:31 operator ">" / string.special "\"%TEMP%\\list.txt\"" = #0184bc
tenmoku-light extensions/grammars/batch/test/sample.bat.golden:31 string.special "\"%TEMP%\\list.txt\"" / operator "2>&1" = #0184bc
tenmoku-light extensions/grammars/batch/test/sample.bat.golden:32 operator ">" / string.special "empty.log" = #0184bc
tenmoku-light extensions/grammars/batch/test/sample.bat.golden:33 operator ">>" / string.special "build.log" = #0184bc
tenmoku-light extensions/grammars/clojure/test/sample.clj.golden:8 function.macro "def" / operator "^" = #0184bc
tenmoku-light extensions/grammars/clojure/test/sample.clj.golden:34 function.macro "when-not" / operator "~" = #0184bc
tenmoku-light extensions/grammars/clojure/test/sample.clj.golden:50 operator "#" / string.special "\"^[A-Z]\"" = #0184bc
tenmoku-light extensions/grammars/cmake/test/sample.cmake.golden:11 punctuation.special "}" / escape "\\\"\\n\\t" = #0184bc
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:32 attribute "@max" / number "1_000" = #986801
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:33 attribute "@mask" / number "0xFF_FF" = #986801
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:34 attribute "@ratio" / number "3.14e-2" = #986801
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:41 attribute "@impl" / constant "true" = #986801
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:44 attribute "@impl" / constant "true" = #986801
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:51 punctuation.special "}" / escape "\\n\\t" = #0184bc
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:54 string.special ":error" / operator "->" = #0184bc
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:82 escape "\\d" / operator "+" = #0184bc
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:82 operator "+" / string.special "-" = #0184bc
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:82 string.special "a" / operator "-" = #0184bc
tenmoku-light extensions/grammars/elixir/test/sample.ex.golden:82 operator "-" / string.special "z" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:20 operator "|" / string.special "ignore" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:20 string.special "ignore" / operator "|" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:49 operator "->" / string.special "zero" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:50 operator "->" / string.special "negative" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:51 operator "->" / string.special "positive" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:58 operator "/" / string.special "big" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:64 operator "->" / string.special "ok" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:65 operator "->" / string.special "timeout" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:70 string.special "error" / operator ":" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:70 operator ":" / string.special "badarg" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:70 string.special "badarg" / operator "->" = #0184bc
tenmoku-light extensions/grammars/erlang/test/sample.erl.golden:71 operator "->" / string.special "ok" = #0184bc
tenmoku-light extensions/grammars/gdscript/test/sample.gd.golden:20 operator "=" / string.special "$Visuals/Sprite" = #0184bc
tenmoku-light extensions/grammars/gdscript/test/sample.gd.golden:21 operator "=" / string.special "%HealthLabel" = #0184bc
tenmoku-light extensions/grammars/gdscript/test/sample.gd.golden:87 operator "=" / string.special "^\"Visuals/Sprite\"" = #0184bc
tenmoku-light extensions/grammars/gomod/test/sample.mod.golden:38 operator "=>" / string.special "../local" = #0184bc
tenmoku-light extensions/grammars/gomod/test/sample.mod.golden:42 operator "=>" / string.special "./third_party/vendored" = #0184bc
tenmoku-light extensions/grammars/gosum/test/sample.sum.golden:1 number "v1.4.0" / attribute "h1" = #986801
tenmoku-light extensions/grammars/gosum/test/sample.sum.golden:3 number "v2.3.1+incompatible" / attribute "h1" = #986801
tenmoku-light extensions/grammars/gosum/test/sample.sum.golden:5 number "v0.0.0-20240719175910-8a7402abbf56" / attribute "h1" = #986801
tenmoku-light extensions/grammars/gosum/test/sample.sum.golden:7 number "v0.10.0" / attribute "h1" = #986801
tenmoku-light extensions/grammars/gosum/test/sample.sum.golden:9 number "v0.29.0-rc.1" / attribute "h1" = #986801
tenmoku-light extensions/grammars/gosum/test/sample.sum.golden:11 number "v1.0.0-20201130134442-10cb98267c6c" / attribute "h1" = #986801
tenmoku-light extensions/grammars/gowork/test/sample.work.golden:12 operator "=>" / string.special "../local" = #0184bc
tenmoku-light extensions/grammars/gowork/test/sample.work.golden:16 operator "=>" / string.special "./exp" = #0184bc
tenmoku-light extensions/grammars/heex/test/sample.heex.golden:36 string.special "~p\"/posts/" / punctuation.special "#{" = #0184bc
tenmoku-light extensions/grammars/heex/test/sample.heex.golden:36 punctuation.special "}" / string.special "\"" = #0184bc
tenmoku-light extensions/grammars/http/test/sample.http.golden:12 markup.link.url "/v1/users" / operator "?" = #0184bc
tenmoku-light extensions/grammars/http/test/sample.http.golden:14 operator "#" / string.special "results" = #0184bc
tenmoku-light extensions/grammars/http/test/sample.http.golden:28 markup.link.url "/v1/users" / string.special "HTTP/1.1" = #0184bc
tenmoku-light extensions/grammars/http/test/sample.http.golden:39 punctuation.special ">> " / string.special "./responses/created.json" = #0184bc
tenmoku-light extensions/grammars/http/test/sample.http.golden:51 punctuation.special ">>! " / string.special "./responses/updated.xml" = #0184bc
tenmoku-light extensions/grammars/http/test/sample.http.golden:83 punctuation.special ">" / string.special "./scripts/save-token.js" = #0184bc
tenmoku-light extensions/grammars/http/test/sample.http.golden:98 punctuation.special "<" / string.special "./data/report.csv" = #0184bc
tenmoku-light extensions/grammars/http/test/sample.http.golden:103 punctuation.special "<" / string.special "./scripts/sign.js" = #0184bc
tenmoku-light extensions/grammars/http/test/sample.http.golden:107 punctuation.special "<" / string.special "./bodies/settings.json" = #0184bc
tenmoku-light extensions/grammars/julia/test/sample.jl.golden:36 punctuation.special "." / string.special ":" = #0184bc
tenmoku-light extensions/grammars/julia/test/sample.jl.golden:36 string.special ":" / operator "+" = #0184bc
tenmoku-light extensions/grammars/julia/test/sample.jl.golden:85 string.special ":a" / operator "=>" = #0184bc
tenmoku-light extensions/grammars/julia/test/sample.jl.golden:85 string.special ":b" / operator "=>" = #0184bc
tenmoku-light extensions/grammars/julia/test/sample.jl.golden:88 operator "=" / string.special "`" = #0184bc
tenmoku-light extensions/grammars/julia/test/sample.jl.golden:89 operator "=" / function.macro "md" = #0184bc
tenmoku-light extensions/grammars/julia/test/sample.jl.golden:94 escape "\\d" / operator "+" = #0184bc
tenmoku-light extensions/grammars/lean/test/sample.lean.golden:49 property "add" / variable.parameter "p" = #e45649
tenmoku-light extensions/grammars/less/test/sample.less.golden:54 tag "&" / property "-label" = #e45649
tenmoku-light extensions/grammars/luau/test/sample.luau.golden:85 punctuation.special "}" / escape "\\n" = #0184bc
tenmoku-light extensions/grammars/nginx/test/sample.conf.golden:53 operator "=" / string.special "/404.html " = #0184bc
tenmoku-light extensions/grammars/nginx/test/sample.conf.golden:57 operator "~*" / string.special "\\.(jpg|jpeg|gif|png)$ " = #0184bc
tenmoku-light extensions/grammars/nu/test/sample.nu.golden:67 escape "\\s" / operator "+" = #0184bc
tenmoku-light extensions/grammars/nu/test/sample.nu.golden:67 escape "\\w" / operator "+" = #0184bc
tenmoku-light extensions/grammars/nu/test/sample.nu.golden:72 string.special "A" / operator "-" = #0184bc
tenmoku-light extensions/grammars/nu/test/sample.nu.golden:72 operator "-" / string.special "Z" = #0184bc
tenmoku-light extensions/grammars/nu/test/sample.nu.golden:72 string.special ":" / escape "\\\\\\w" = #0184bc
tenmoku-light extensions/grammars/nu/test/sample.nu.golden:72 escape "\\\\\\w" / operator "+" = #0184bc
tenmoku-light extensions/grammars/nu/test/sample.nu.golden:73 attribute "n" / number "5" = #986801
tenmoku-light extensions/grammars/ocaml/test/sample.ml.golden:74 string.special "%g" / escape "\\n" = #0184bc
tenmoku-light extensions/grammars/properties/test/sample.properties.golden:20 operator "=" / escape "\\u3053\\u3093\\u306b\\u3061\\u306f" = #0184bc
tenmoku-light extensions/grammars/properties/test/sample.properties.golden:31 punctuation.special "${" / string.special "vault" = #0184bc
tenmoku-light extensions/grammars/properties/test/sample.properties.golden:31 string.special "vault" / punctuation.special "::" = #0184bc
tenmoku-light extensions/grammars/properties/test/sample.properties.golden:32 punctuation.special "${" / string.special "env" = #0184bc
tenmoku-light extensions/grammars/properties/test/sample.properties.golden:32 string.special "env" / punctuation.special "::" = #0184bc
tenmoku-light extensions/grammars/proto/test/sample.proto.golden:2 operator "=" / string.special "\"proto3\"" = #0184bc
tenmoku-light extensions/grammars/puppet/test/sample.pp.golden:24 punctuation.special "}" / escape "\\n" = #0184bc
tenmoku-light extensions/grammars/scss/test/sample.scss.golden:64 tag "&" / property "__title" = #e45649
tenmoku-light extensions/grammars/solidity/test/sample.sol.golden:2 operator " ^" / string.special "0.8.20" = #0184bc
tenmoku-light extensions/grammars/ssh_config/test/sample.ssh_config.golden:7 string.special "??" / operator "!" = #0184bc
tenmoku-light extensions/grammars/ssh_config/test/sample.ssh_config.golden:60 operator "+" / string.special "ssh-ed25519" = #0184bc
tenmoku-light extensions/grammars/starlark/test/sample.bzl.golden:72 string.special "a" / operator "-" = #0184bc
tenmoku-light extensions/grammars/starlark/test/sample.bzl.golden:72 operator "-" / string.special "z" = #0184bc
tenmoku-light extensions/grammars/starlark/test/sample.bzl.golden:72 operator "+" / escape "\\d" = #0184bc
tenmoku-light extensions/grammars/starlark/test/sample.bzl.golden:72 escape "\\d" / operator "*" = #0184bc
tenmoku-light extensions/grammars/svelte/test/sample.svelte.golden:58 string.special "a" / operator "-" = #0184bc
tenmoku-light extensions/grammars/svelte/test/sample.svelte.golden:58 operator "-" / string.special "z" = #0184bc
tenmoku-light extensions/grammars/svelte/test/sample.svelte.golden:58 operator "+" / escape "\\d" = #0184bc
tenmoku-light extensions/grammars/svelte/test/sample.svelte.golden:58 escape "\\d" / operator "*" = #0184bc
tenmoku-light extensions/grammars/svelte/test/sample.svelte.golden:102 property "done" / tag "span" = #e45649
tenmoku-light extensions/grammars/terraform/test/sample.tf.golden:65 operator "=" / string.special "<<-EOT" = #0184bc
tenmoku-light extensions/grammars/typst/test/sample.typ.golden:36 markup.heading "= Introduction " / tag "<intro>" = #e45649
tenmoku-light extensions/grammars/vbnet/test/sample.vb.golden:74 operator "=" / string.special "#1/15/2024#" = #0184bc
tenmoku-light extensions/grammars/vbscript/test/sample.vbs.golden:10 operator "=" / string.special "#1/1/2000#" = #0184bc
tenmoku-light extensions/grammars/verse/test/sample.verse.golden:6 constant "MaxRounds" / attribute "<public>" = #986801
tenmoku-light extensions/grammars/verse/test/sample.verse.golden:19 constant "bonus" / attribute "<public>" = #986801
tenmoku-light extensions/grammars/verse/test/sample.verse.golden:47 operator " =" / function.macro "button_device" = #0184bc
tenmoku-light extensions/grammars/verse/test/sample.verse.golden:52 constant "RoundCount" / attribute "<public>" = #986801
tenmoku-light extensions/grammars/verse/test/sample.verse.golden:54 constant "Score" / attribute "<private>" = #986801
tenmoku-light extensions/grammars/vue/test/sample.vue.golden:12 string.special "a" / operator "-" = #0184bc
tenmoku-light extensions/grammars/vue/test/sample.vue.golden:12 operator "-" / string.special "z" = #0184bc
tenmoku-light extensions/grammars/vue/test/sample.vue.golden:12 operator "+" / escape "\\d" = #0184bc
tenmoku-light extensions/grammars/vue/test/sample.vue.golden:12 escape "\\d" / operator "*" = #0184bc
tenmoku-light extensions/grammars/vue/test/sample.vue.golden:85 property "todo" / tag "li" = #e45649
tenmoku-light extensions/grammars/vue/test/sample.vue.golden:90 property "done" / tag "h1" = #e45649
tenmoku-light extensions/grammars/wit/test/sample.wit.golden:92 operator "=" / string.special "1.1.0" = #0184bc
tenmoku-light extensions/grammars/wit/test/sample.wit.golden:110 operator "=" / string.special "1.0.0" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:7 string.special "square" / operator "::" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:7 operator "::" / string.special "usage" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:7 string.special "usage" / operator "=" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:8 string.special "scale" / operator "::" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:8 operator "::" / string.special "negative" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:8 string.special "negative" / operator "=" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:15 string.special "scale" / operator "::" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:15 operator "::" / string.special "negative" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:25 operator "=" / escape "\\[Alpha]" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:25 escape "\\[Alpha]" / operator "+" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:27 operator "=" / escape "\\[LeftAngleBracket]" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:60 operator "<<" / string.special "Developer`" = #0184bc
tenmoku-light extensions/grammars/wolfram/test/sample.wl.golden:62 operator "=[" / string.special "population of France" = #0184bc
tenmoku-ember crates/fe-syntax/tests/golden/go.go.golden:18 string.special "/" / escape "\\d" = #8fb5a8
tenmoku-ember crates/fe-syntax/tests/golden/ruby.rb.golden:63 string.special "/" / escape "\\A" = #8fb5a8
tenmoku-ember crates/fe-syntax/tests/golden/ruby.rb.golden:63 string.special "-" / escape "\\d" = #8fb5a8
tenmoku-ember crates/fe-syntax/tests/golden/ruby.rb.golden:63 escape "\\z" / string.special "/" = #8fb5a8
tenmoku-ember crates/fe-syntax/tests/golden/ruby.rb.golden:85 string.special "/" / escape "\\A" = #8fb5a8
tenmoku-ember crates/fe-syntax/tests/golden/ruby.rb.golden:85 string.special "-" / escape "\\d" = #8fb5a8
tenmoku-ember crates/fe-syntax/tests/golden/ruby.rb.golden:85 escape "\\z" / string.special "/i" = #8fb5a8
tenmoku-ember crates/fe-syntax/tests/golden/rust.rs.golden:89 string.special "-" / escape "\\w" = #8fb5a8
tenmoku-ember crates/fe-syntax/tests/golden/tsx.tsx.golden:62 escape "\\w" / string.special "-" = #8fb5a8
tenmoku-ember extensions/grammars/http/test/sample.http.golden:28 markup.link.url "/v1/users" / string.special "HTTP/1.1" = #8fb5a8
tenmoku-ember extensions/grammars/nu/test/sample.nu.golden:72 string.special ":" / escape "\\\\\\w" = #8fb5a8
tenmoku-ember extensions/grammars/ocaml/test/sample.ml.golden:74 string.special "%g" / escape "\\n" = #8fb5a8
```

</details>

<details>
<summary>Yohen's 77 findings at the base commit</summary>

```
yohen crates/fe-syntax/tests/golden/gitattributes.golden:9 punctuation.special "\"" / variable.builtin "text" = #c7a5e6
yohen crates/fe-syntax/tests/golden/html.html.golden:69 keyword "of" / variable.builtin "document" = #c7a5e6
yohen crates/fe-syntax/tests/golden/javascript.js.golden:33 keyword "return" / variable.builtin "this" = #c7a5e6
yohen crates/fe-syntax/tests/golden/lua.lua.golden:21 keyword "local" / variable.builtin "self" = #c7a5e6
yohen crates/fe-syntax/tests/golden/lua.lua.golden:25 keyword "return" / variable.builtin "self" = #c7a5e6
yohen crates/fe-syntax/tests/golden/lua.lua.golden:40 keyword "if" / variable.builtin "self" = #c7a5e6
yohen crates/fe-syntax/tests/golden/make.mk.golden:31 punctuation.special "$" / variable.builtin "@" = #c7a5e6
yohen crates/fe-syntax/tests/golden/make.mk.golden:31 variable.builtin "@" / punctuation.special "$" = #c7a5e6
yohen crates/fe-syntax/tests/golden/make.mk.golden:31 punctuation.special "$" / variable.builtin "^" = #c7a5e6
yohen crates/fe-syntax/tests/golden/make.mk.golden:31 variable.builtin "^" / punctuation.special "$(" = #c7a5e6
yohen crates/fe-syntax/tests/golden/make.mk.golden:34 punctuation.special "$" / variable.builtin "@" = #c7a5e6
yohen crates/fe-syntax/tests/golden/make.mk.golden:34 variable.builtin "@" / punctuation.special "$" = #c7a5e6
yohen crates/fe-syntax/tests/golden/make.mk.golden:34 punctuation.special "$" / variable.builtin "<" = #c7a5e6
yohen crates/fe-syntax/tests/golden/make.mk.golden:37 punctuation.special "$" / variable.builtin "@" = #c7a5e6
yohen crates/fe-syntax/tests/golden/rust.rs.golden:17 keyword "mut" / variable.builtin "self" = #c7a5e6
yohen crates/fe-syntax/tests/golden/rust.rs.golden:30 keyword "mut" / variable.builtin "self" = #c7a5e6
yohen crates/fe-syntax/tests/golden/rust.rs.golden:45 keyword "mut" / variable.builtin "self" = #c7a5e6
yohen crates/fe-syntax/tests/golden/rust.rs.golden:47 keyword "while" / variable.builtin "self" = #c7a5e6
yohen crates/fe-syntax/tests/golden/typescript.ts.golden:28 keyword "return" / variable.builtin "this" = #c7a5e6
yohen crates/fe-syntax/tests/golden/typescript.ts.golden:67 keyword "typeof" / variable.builtin "window" = #c7a5e6
yohen crates/fe-syntax/tests/golden/xml.xml.golden:7 tag "shelf" / string.special "EMPTY" = #7fc9be
yohen crates/fe-syntax/tests/golden/xml.xml.golden:8 tag "extra" / string.special "ANY" = #7fc9be
yohen extensions/grammars/batch/test/sample.bat.golden:19 keyword "if " / variable.builtin "%ERRORLEVEL%" = #c7a5e6
yohen extensions/grammars/elixir/test/sample.ex.golden:12 string.special "name: " / module "String" = #7fc9be
yohen extensions/grammars/fsharp/test/sample.fs.golden:19 keyword "member" / variable.builtin "this" = #c7a5e6
yohen extensions/grammars/fsharp/test/sample.fs.golden:20 keyword "member" / variable.builtin "this" = #c7a5e6
yohen extensions/grammars/fsharp/test/sample.fs.golden:21 keyword "member" / variable.builtin "this" = #c7a5e6
yohen extensions/grammars/fsharp/test/sample.fs.golden:25 keyword "override" / variable.builtin "_" = #c7a5e6
yohen extensions/grammars/gdscript/test/sample.gd.golden:88 keyword "while" / variable.builtin "self" = #c7a5e6
yohen extensions/grammars/gdscript/test/sample.gd.golden:90 keyword "or" / variable.builtin "super" = #c7a5e6
yohen extensions/grammars/handlebars/test/sample.hbs.golden:15 punctuation.special "{{" / variable.builtin "this" = #c7a5e6
yohen extensions/grammars/hcl/test/sample.hcl.golden:7 punctuation.special "${" / variable.builtin "var" = #c7a5e6
yohen extensions/grammars/hcl/test/sample.hcl.golden:22 punctuation.special "${" / variable.builtin "local" = #c7a5e6
yohen extensions/grammars/hcl/test/sample.hcl.golden:37 keyword "in" / variable.builtin "local" = #c7a5e6
yohen extensions/grammars/hcl/test/sample.hcl.golden:38 keyword "in" / variable.builtin "local" = #c7a5e6
yohen extensions/grammars/hcl/test/sample.hcl.golden:38 punctuation.special "${" / variable.builtin "count" = #c7a5e6
yohen extensions/grammars/hcl/test/sample.hcl.golden:47 punctuation.special "${" / variable.builtin "local" = #c7a5e6
yohen extensions/grammars/hcl/test/sample.hcl.golden:48 keyword "if" / variable.builtin "local" = #c7a5e6
yohen extensions/grammars/hcl/test/sample.hcl.golden:53 keyword "in" / variable.builtin "local" = #c7a5e6
yohen extensions/grammars/http/test/sample.http.golden:28 markup.link.url "/v1/users" / string.special "HTTP/1.1" = #7fc9be
yohen extensions/grammars/jsonnet/test/sample.jsonnet.golden:76 keyword "if" / variable.builtin "std" = #c7a5e6
yohen extensions/grammars/latex/test/sample.tex.golden:24 markup.heading "A. Author" / function "\\and" = #f2c77a
yohen extensions/grammars/latex/test/sample.tex.golden:24 function "\\and" / markup.heading "B. Writer" = #f2c77a
yohen extensions/grammars/luau/test/sample.luau.golden:46 keyword "return" / variable.builtin "self" = #c7a5e6
yohen extensions/grammars/luau/test/sample.luau.golden:64 keyword "in" / variable.builtin "self" = #c7a5e6
yohen extensions/grammars/luau/test/sample.luau.golden:84 keyword "if" / variable.builtin "self" = #c7a5e6
yohen extensions/grammars/luau/test/sample.luau.golden:85 punctuation.special "{" / variable.builtin "self" = #c7a5e6
yohen extensions/grammars/nginx/test/sample.conf.golden:32 keyword "map" / variable.builtin "$http_upgrade" = #c7a5e6
yohen extensions/grammars/nginx/test/sample.conf.golden:70 keyword "if" / variable.builtin "($invalid_referer)" = #c7a5e6
yohen extensions/grammars/nu/test/sample.nu.golden:75 punctuation.special "$" / variable.builtin "in" = #c7a5e6
yohen extensions/grammars/nu/test/sample.nu.golden:75 punctuation.special "$" / variable.builtin "in" = #c7a5e6
yohen extensions/grammars/objc/test/sample.m.golden:55 keyword "return" / variable.builtin "self" = #c7a5e6
yohen extensions/grammars/perl/test/sample.pl.golden:6 type "constant" / string.special "PI" = #7fc9be
yohen extensions/grammars/puppet/test/sample.pp.golden:114 keyword "node" / variable.builtin "default" = #c7a5e6
yohen extensions/grammars/racket/test/sample.rkt.golden:1 keyword "#lang " / variable.builtin "racket/base" = #c7a5e6
yohen extensions/grammars/ssh_config/test/sample.ssh_config.golden:7 module "Host" / string.special "*" = #7fc9be
yohen extensions/grammars/ssh_config/test/sample.ssh_config.golden:7 string.special "*" / tag ".work.example.com" = #7fc9be
yohen extensions/grammars/ssh_config/test/sample.ssh_config.golden:7 tag "build-" / string.special "??" = #7fc9be
yohen extensions/grammars/ssh_config/test/sample.ssh_config.golden:17 module "Host" / tag "bastion" = #7fc9be
yohen extensions/grammars/ssh_config/test/sample.ssh_config.golden:25 module "Host" / tag "db" = #7fc9be
yohen extensions/grammars/ssh_config/test/sample.ssh_config.golden:48 module "Host" / string.special "*" = #7fc9be
yohen extensions/grammars/terraform/test/sample.tf.golden:32 punctuation.special "${" / variable.builtin "var" = #c7a5e6
yohen extensions/grammars/terraform/test/sample.tf.golden:35 punctuation.special "${" / variable.builtin "local" = #c7a5e6
yohen extensions/grammars/terraform/test/sample.tf.golden:39 keyword "in" / variable.builtin "local" = #c7a5e6
yohen extensions/grammars/terraform/test/sample.tf.golden:47 keyword "?" / variable.builtin "var" = #c7a5e6
yohen extensions/grammars/terraform/test/sample.tf.golden:67 punctuation.special "${" / variable.builtin "local" = #c7a5e6
yohen extensions/grammars/terraform/test/sample.tf.golden:68 keyword "if" / variable.builtin "var" = #c7a5e6
yohen extensions/grammars/vim/test/sample.vim.golden:3 keyword "set" / variable.builtin "nocompatible" = #c7a5e6
yohen extensions/grammars/vim/test/sample.vim.golden:4 keyword "set" / variable.builtin "number" = #c7a5e6
yohen extensions/grammars/vim/test/sample.vim.golden:5 keyword "set" / variable.builtin "tabstop" = #c7a5e6
yohen extensions/grammars/vim/test/sample.vim.golden:6 keyword "set" / variable.builtin "listchars" = #c7a5e6
yohen extensions/grammars/vim/test/sample.vim.golden:62 keyword "setlocal" / variable.builtin "spell" = #c7a5e6
yohen extensions/grammars/vim/test/sample.vim.golden:71 keyword "set" / variable.builtin "guifont" = #c7a5e6
yohen extensions/grammars/wat/test/sample.wast.golden:107 string.special "\"counter\"" / module "$counter" = #7fc9be
yohen extensions/grammars/wat/test/sample.wast.golden:134 module "$lanes" / string.special "\"lane\"" = #7fc9be
yohen extensions/grammars/wat/test/sample.wast.golden:135 module "$lanes" / string.special "\"nan\"" = #7fc9be
yohen extensions/grammars/zig/test/sample.zig.golden:63 keyword "defer" / variable.builtin "_" = #c7a5e6
```

</details>
