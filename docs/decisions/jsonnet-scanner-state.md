# tree-sitter-jsonnet's scanner state leaks between parses

Found adding the Jsonnet extension (T2276), at
sourcegraph/tree-sitter-jsonnet `ddd075f1939aed8147b7aa67f042eda3fce22790`.
Not yet reported upstream.

`src/scanner.c` keeps `inside_node`, `ending_char` and `level_count` in
globals. `tree_sitter_jsonnet_external_scanner_deserialize` returns at once
when `length` is 0, which is how tree-sitter asks for a fresh state, so the
globals keep whatever the last scan left.

To reproduce, parse `{ a: 'x`, then with the same parser or another:

```jsonnet
{ a: |||
    y
  |||, b: 'it' }
```

The first parse ends with `inside_node` set. The second then never returns a
`_string_start` for `|||`, and the text block is an `ERROR` node. Quoted
strings still parse, through the grammar's own `'` and `"` tokens.

The fix, in `extensions/grammars/jsonnet/scanner-reset.patch`, calls
`reset_state()` at the top of `deserialize`. The state is still shared by
parsers running at once in one address space, which a fix upstream should
also move into a `create`d payload.
