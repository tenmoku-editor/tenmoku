# Luau's scanner drops `realloc`'s result

Status: patched in our build; not yet reported upstream. The text under "The
report" is ready to file.

## Our fix

`extensions/grammars/luau/scanner-realloc.patch`, listed in that directory's
`grammar-source.toml` and applied by `scripts/build-grammar-wasm.sh`
(`extensions/grammars/README.md`, "Patching a grammar's source"). When
upstream has a fix, move `rev` to it and delete the patch and the `patches`
line.

The patch does more than the one-line fix: it also checks the result. Our
modules' allocator (`vendor/tree-sitter/src/wasm-stdlib/external_scanner_allocator.c`)
returns `NULL` once a scanner's heap would pass 4 MiB, which a name of about
two million characters reaches. The scanner then frees the old buffer and
returns `false`, as it already does for every name that isn't a keyword.

In that allocator, `realloc` grows the last block in place, so a long name
that parses cleanly with the unpatched module says nothing about whether the
code is safe. The sample's long names (`test/sample.luau`) cover the growth
path; they can't be relied on to show the bug. A name of 2,200,000 characters
does: the unpatched module fails to parse a file declaring one, and the
patched module parses it with no error (checked by hand on 2026-11-28).

## The report

For https://github.com/polychromatist/tree-sitter-luau.

**Title:** External scanner ignores `ts_realloc`'s result: use after free on
names longer than 255 characters

**Commit:** `71b03e66b2c8dd04e0133c9b998a54a58f239ca4`

**Where:** `process_name` in `src/scanner.c`. Line 429 allocates the buffer
(`INITIAL_NAME_CAPACITY` is 256), and lines 434 to 438 grow it:

```c
434    if (name_size + 1 == name_capacity) {
435      name_capacity = name_capacity << 1;
436      ts_realloc(name, name_capacity * sizeof(char));
437      memset(name + name_size, 0, name_size * sizeof(char));
438    }
439    name[name_size++] = (char)lexer->lookahead;
```

**What happens:** line 436 discards the pointer `ts_realloc` returns. It runs
for a name of 256 characters or more, and again at 512, 1024 and so on. If
the block moves, `name` points to freed memory: lines 437, 439 and 446 write
to it, line 448 reads it, and line 452 frees it a second time. If the block
can't grow, `name` is still the old, smaller buffer, and the same writes run
past its end. Either can corrupt the heap or crash the parser on valid Luau.

**Fix:**

```diff
-      ts_realloc(name, name_capacity * sizeof(char));
+      name = ts_realloc(name, name_capacity * sizeof(char));
```

An allocator that returns `NULL` rather than aborting also needs a check
after it, and after the `ts_calloc` on line 429.
