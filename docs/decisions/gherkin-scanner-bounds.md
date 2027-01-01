# tree-sitter-gherkin's scanner reads past two arrays

Status: patched in our build; not yet reported upstream.

Found by reading the source while adding the Gherkin extension, at
binhtddev/tree-sitter-gherkin `6bd665dd7d4159c63c0b7a9f69d784f3315328c1`.

- `advance_text` (`src/scanner.c`) compares the lookahead with its text until
  they differ, without stopping at the text's NUL. At the end of the file the
  lookahead is 0 too, so a file ending in `#language` reads on past the string.
- `Name_get_i_p1` (`src/gherkin/array_trie.h`) searches a node's children for
  a character. When the character sorts after every child, the search ends one
  past the last, and that entry is read and compared anyway. It's another
  node's entry, which could match a keyword that isn't there, or for the last
  node, memory past the array.

The fix, `extensions/grammars/gherkin/scanner-bounds.patch`, stops the first at
the NUL and checks the second's index against the range it searched. When
upstream has it, move `rev` there and delete the patch and the `patches` line.
