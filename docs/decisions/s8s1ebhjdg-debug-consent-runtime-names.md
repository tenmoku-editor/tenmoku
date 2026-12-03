# Debug consent: Ruby's `-r` lookup and JVM class paths (T742)

Closes T662's review findings F16 and F19, the first known limit of
`33yesdawdk-debug-adapter-consent.md`. The code is
`crates/fe-workbench/src/debug_consent.rs`.

## Calls

- **One contextual parser** (`readings`, `contextual`) finds what only the
  option before it, or the variable holding it, explains: JVM class, module and
  library paths, Ruby's `-I` and `-r`, `CLASSPATH` and `RUBYLIB`. Anchoring,
  hashing and watching all read it.
- **Where it stops.** On a `java` command line, at the main class, `-jar`'s jar
  or the main module; on a `ruby` one, at `--` or the script. What follows is
  the program's own and isn't rewritten.
- **Anchored.** Every relative class, module or library path entry is the
  extension's, whether or not it's there, and an empty one is the extension's
  folder (the JVM reads it as the starting folder). Relative `-I` entries and
  `-r./x` too. A name Ruby looks up is left as written.
- **Hashed wherever it is.** A class path entry or a required file outside the
  extension is hashed too: a file by its content, a folder by its whole tree
  within the package limits (past them, unverifiable), `dir/*` by each `.jar`
  in `dir`, a missing entry as missing. Library and `-I` folders are hashed
  only inside the extension.
- **Ruby's lookup.** `$LOAD_PATH` is the command line's `-I`, `RUBYOPT`'s, then
  `RUBYLIB`'s; each suffix is tried through all folders before the next. A `~`
  whose home isn't known (another user's) is unverifiable.
- **Unresolved is flagged and can't be allowed** (review round 2). A `-r` name
  those folders don't hold is recorded as `unverifiable unresolved-name <name>`.
  Ruby would look further, in its own folders and its gems', and a change to
  what it loads there couldn't be seen, so consent isn't taken for it.
- **Watched outside, here.** kiln watches only an extension's own files, so
  `debug_consent` watches, with `kiln_core::watch::ConfigWatcher`, what class
  paths and `-r` lookups read outside it. An adapter reading more than 10,000
  paths there is unverifiable (review round 3).
- **A native library for a bare name is unverifiable** (review round 3).
  `-rfoo` found only as `foo.so` in the invocation's folders is hashed, but
  Ruby would load a `foo.rb` from its own or a gem's folder first. `-rfoo.so`
  and `-r./foo` are read as found.

## Known limits

- Ruby's built-in and gem folders aren't searched: they're known only by
  running the interpreter, which may be the extension's own and isn't run
  before consent, and gems are chosen by RubyGems' activation rules. So an
  adapter using `-rjson` or `-rbundler/setup` can't be allowed unless its `-I`
  folders hold the library as `.rb`.
- What an `@argfile` holds is hashed as a file, but its own class path isn't
  parsed.
- A `java` command line with no class path reads the starting folder, as does
  a jar manifest's own `Class-Path`; neither is an entry the adapter lists.
