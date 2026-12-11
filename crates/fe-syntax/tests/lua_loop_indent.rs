#![cfg(feature = "lua")]

use fe_syntax::{
    IndentSuggestion::{self, Relative},
    language_by_name,
};

#[path = "support/new_row.rs"]
mod new_row;

fn after(text: &str, row: u32) -> Option<IndentSuggestion> {
    new_row::after(language_by_name("lua").unwrap(), text, row)
}

#[test]
fn an_unclosed_lua_loop_indents_its_next_row() {
    for header in [
        "for i = 1, 2 do",
        "for k, v in pairs(t) do",
        "while x do",
        "do",
        "repeat",
    ] {
        assert_eq!(
            after(header, 0),
            Some(Relative {
                basis_row: 0,
                delta: 1
            }),
            "{header}"
        );
    }
    for (text, row) in [
        ("function f()\n    for i = 1, 2 do", 1),
        ("if x then\n    while y do", 1),
    ] {
        assert_eq!(
            after(text, row),
            Some(Relative {
                basis_row: 1,
                delta: 1
            }),
            "{text}"
        );
    }
}
