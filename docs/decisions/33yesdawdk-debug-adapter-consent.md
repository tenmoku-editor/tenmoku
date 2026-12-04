# Extension-contributed debug adapters: design calls (debugger D15)

Card T662 (Mac T1859), under `docs/decisions/r1b9dw3g0g-debugger.md` §3
("Extension-contributed adapters") and §13 Q1, which made debug adapters a
stage-1 extension kind (recorded in `vmtnmkay62-extensions-and-plugins.md` §8).
The code is `crates/fe-workbench/src/debug_consent.rs`, fe-dap's registry, and
the kind's registration in `crates/fastedit/src/config.rs`.

## Calls

- **Beside `lsp_consent.rs`, not generalised from it.** `debug_consent.rs`
  reuses `Invocation` (the hashed files, the interpreter flag) and `Decision`,
  and copies the consent store into its own file,
  `extensions-debug-consent.toml`. Language servers' gate also tracks each
  root's last launch, to restart it under a new grant; a debug session starts
  afresh each time, so there's nothing to restart, and generalising would have
  meant reshaping `lsp_consent.rs` for a feature it doesn't need.
- **Checked twice.** fe-dap's registry holds an extension's spec to its grant
  as a start resolves it (`Registry::set_extension_check`, `Status::Refused`),
  which gives the start's toast its words. The authority is the session's
  launcher: when the registry says the resolved adapter is an extension's held
  to its grant (`Registry::held_to_consent`, provenance from the resolution
  itself), `debug_consent::gate` wraps it with the extension's spec that
  session resolved. Each launch, a relaunch too, must launch that spec (the
  user's own overrides on top aren't the extension's and aren't checked), and
  that spec's invocation, worked out again at the launch, must be the one the
  adapter is granted now. It's never the grant's stored spec, so a session
  resolved before the user granted a changed contribution can't relaunch its
  old invocation. Since T799 what's compared is the spec bound to the
  package's snapshot (below). The extension must still be installed (its manifest on
  disk). An override of the user's releases only what it replaces: the adapter
  stays held while its executable, its arguments or a variable of its
  environment is still the extension's. A built-in, a host spec, or one whose
  every such part the user's `[debug.adapters.<name>]` replaces isn't gated.
- **One reading of environment values** (`env_names`, `option_words`,
  `word_parts`) serves anchoring, hashing and watching. Each reader is
  matched to the program that reads the variable, checked against its
  source:

  | Variable | Splits at | Quotes | Anchored |
  |---|---|---|---|
  | `LD_PRELOAD` | space or colon (glibc `" :"`) | none | relative paths with a `/` (a bare name is the loader's search) |
  | `LD_AUDIT` | colon only (glibc) | none | as `LD_PRELOAD` |
  | `DYLD_INSERT_LIBRARIES` | space or colon, as C6 asks; dyld itself splits at colons only, so its colon entries are hashed and watched too | none | as `LD_PRELOAD` |
  | `NODE_OPTIONS` | ASCII space only (`node_options.cc`) | `"`, with `\` escapes inside | `./x`, `../x`, or a name in the extension |
  | `JAVA_TOOL_OPTIONS`, `_JAVA_OPTIONS`, `JDK_JAVA_OPTIONS` | C `isspace`: space, `\t`, `\n`, `\v`, `\f`, `\r` (`arguments.cpp`, the launcher's `args.c`) | `'` or `"`, no escapes | as node |
  | `PERL5OPT`, `RUBYOPT` | C `isspace` | none | as node |
  | path lists (`PATH`, `PYTHONPATH`, `NODE_PATH`, `CLASSPATH`…) | the list separator, entries whole | none | every relative entry |
  | any other | the list separator, entries whole | none | an entry naming something in the extension |

  In option words, and in arguments, as the program they go to reads them
  (the command's name says which: `java`, `node`, `perl`, `ruby`):
  - a `--flag=value`'s value;
  - for the JVM:
    - a `-javaagent:`/`-agentpath:` path, before the agent's own `=options`;
    - an `@argfile`'s file;
    - `java.security.properties`/`java.security.policy`'s file, past the
      `==` override and a `file:`;
    - each entry of a class, module or library path, as a property, an
      option or the word after `-cp`;
  - for Perl, an attached `-I<dir>`; for Ruby, an attached `-I<dir>` or
    `-r<file>`. A switch such as `-r./x` is never rewritten,
  but for a list attached to one. A class path's
  `lib/*` stands for the folder `lib`. Only the words anchoring changes are
  written again, quoted for their runtime; the rest stay as written. Which
  reading applies never depends on whether some entry exists. A
  `DYLD_INSERT_LIBRARIES` path holding a space is split, as C6 asks: anchored
  so, it fails to load rather than running anything unhashed.
- **What arguments name, by absolute path.** A relative command with a `/`,
  and each relative argument or `--flag=value`'s value that names something
  inside the extension's directory, are passed as absolute paths. The adapter
  starts in the debuggee's folder.
- **Folders are hashed whole.** A folder an argument or environment value
  names is hashed by every entry under it, by its path under the folder:
  - a regular file by its contents;
  - a symlink, to a folder inside or out, or to nothing, by every link
    resolving it passes through and what each reads. kiln's public
    `kiln::extensions::symlinks_along` resolves the path as the system does,
    following links inside a link's target too.

  The walk is breadth first, by name. A link to a folder already reached is
  recorded but not walked again, so loops end and retargeting any link on
  the way is a change, even one ending where it did. Every named path and
  the command count the same way, by their whole link chain. kiln's
  fingerprint records the same chains for every listed path, and the watch
  list holds named folders and every link, inside or leading out. So a
  retarget anywhere on the way reaches the app from the watcher alone.
- **Run from a snapshot** (T799). The granted package is copied, read-only, to
  `extensions-debug-packages/<package hash>` beside the consent file, by the
  language servers' code (`lsp_consent_snapshot.rs`: `Snapshots`, `Session`,
  `Package`, `Running`). The store is the adapters' own (`Store`), as each is
  collected by what its own consent file grants.
  - What's hashed is read in the snapshot and written as installed, so the
    user is asked about installed paths.
  - What's handed and launched (`bound`) is the invocation with every path it
    names in the package on the snapshot: its command, arguments, option
    values, path lists and environment. Anchoring decides which relative names
    are the extension's; `Package::rebase_text` rebases what it wrote. A list
    in an argument or option of a program whose options aren't known is
    anchored, entry by entry, when some entry is in the package: each relative
    one is then the extension's, there or not: an empty one is its directory,
    and one under `~` or a number (`main.c:12`) is under it too. If the
    extension's directory or its snapshot's holds the separator, an adapter
    whose arguments or environment hold such a list can't be granted. The first may follow a `key=`, a long
    switch's `:` (`-Xbootclasspath/a:x:y`) or a one-letter switch, whose path
    is anchored there or not (`-Ix:y`, as the review of round 3 ruled).
  - A package changed after the grant, in place or removed, keeps running as
    granted until the user decides. It's asked about when evaluated again, and
    a start or launch that finds the installed package's hash changed has it
    evaluated again at once, with no reload (T800's prompt then asks).
    A change outside the package (a class path entry, a library Ruby finds)
    still refuses.
  - Each launch holds the snapshot, until the process ends, and hashes it again.
    One missing or changed is refused. The next evaluation makes it again if the
    installed package is still that one and nothing holds it (a changed one the
    session holds waits for the next session, as a language server's does).
  - Not grantable: a package `lsp_consent_snapshot.rs` can't copy (an absolute
    link into itself, a relative one out of it), or an invocation that would
    still reach the installed directory: its path inside some other text
    (`sh -c ". <dir>/x"`), a path that climbs out and back in, or one
    through a link elsewhere that leads there.
- **The whole package is bound.** `Invocation::of` (T1978) hashes every file
  under the extension's directory, so a change anywhere in it asks again,
  named or not, and kiln watches every entry of a package that contributes an
  adapter. What the named inputs add on top is what they lead to and how they
  are passed.
- **Fail closed.** An invocation with an input that exists but can't be read
  or verified (an unreadable folder or file, an execute-only program, a FIFO,
  socket or device), or whose package is `incomplete`, can't be granted, isn't
  taken as granted whatever a stored decision says, and is refused at every
  start and launch. This replaced a per-process counter meant never to equal
  itself: it restarted at 0 each session and was stored with a grant, so it
  could match after a restart.
- **Regular files only.** Only regular files are read, opened without
  blocking and checked again once open, so a FIFO is never waited on, even
  one swapped in between the check and the open.
- **Withdrawn at once.** A new adapter set drops every adapter no longer given,
  or given changed, before the off-thread work, and a new consent file drops
  the old one's grants. kiln gives the app a new set only after hashing the
  extensions' files, so `debug_consent` also follows kiln's disabled list, the
  trust decisions, and kiln's loaded list. kiln publishes that list at once on
  a trust or workspace-root change. An adapter of an extension disabled, of a
  workspace no longer trusted, or of a workspace kiln no longer has loaded is
  withdrawn as that happens. A withdrawal drops the evaluation under way and
  starts another. An evaluation's result keeps only adapters still given whose
  extension is still installed as kiln gave it: the installation path (kept
  apart from the canonical directory consent is keyed by) still holds the
  manifest and still leads to that directory. So a removed extension, or the
  removed symlink of one installed as a link, is neither asked about nor
  handed, and a launch of it is refused, before kiln's reload arrives.
- **A granted adapter is handed as granted**: its granted executable, arguments
  and environment, on its snapshot. One whose invocation changed is asked about
  and keeps starting as granted while the checks pass; one whose program wasn't
  found when granted isn't handed.
- **An extension's `java` replaces the built-in**, so a start doesn't go
  through jdtls when a granted extension adapter has that name.
- **The kind's schema and reader are in `debug_consent.rs`** (fe-workbench has
  no schemars; kiln-plugin's `plugin_kind` is the precedent), so the trust test
  in fe-workbench reads real manifests through kiln. config.rs registers the
  kind beside `lsp` and adds it to `WORKSPACE_KINDS`; main.rs sets the consent
  file. The API version stays 1.1.
- **Scope grew** by `debug_session.rs`, `debug_session/launch.rs` (the registry
  gets the granted adapters, the launcher is gated, a refusal is a start's
  error) and `fastedit/src/main.rs` (the consent file).
- **Not here:** a consent prompt, or an extensions-list row, for adapters, so
  until T800 (the prompt) none can be allowed and none starts. The functions it
  needs (`pending_adapter_consents`,
  `grant_extension_adapter`, `decline_extension_adapter`) are public.

## Known limits

- A `DYLD_INSERT_LIBRARIES` path holding a space fails to load (C6's reading).
- A snapshot's path is the state directory's. If that holds a space, an
  adapter whose `RUBYOPT` or `PERL5OPT` names its own files can't be granted,
  as those variables have no quoting.
- A program that finds its extension's directory some other way (a fixed path
  built at run time) reads the installed directory.
