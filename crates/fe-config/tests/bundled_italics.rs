//! Which captures each bundled theme draws italic in its own
//! `[syntax_style]` table.

use fe_config::{FontStyle, themes::bundled_themes};

/// Code that is a different kind from the text around it.
const OTHER_KIND: [&str; 5] = [
    "variable.builtin",
    "variable.parameter",
    "type.parameter",
    "attribute",
    "label",
];

/// The names `id`'s table sets italic, sorted.
fn expected(id: &str) -> Vec<&'static str> {
    let mut names = match id {
        "tenmoku-dark" | "tenmoku-light" | "tenmoku-ember" | "yohen" | "hakuji" | "kohiki" => {
            [&["comment"], &OTHER_KIND[..]].concat()
        }
        "vscode-monokai" => vec!["type.builtin", "variable.parameter"],
        "catppuccin-mocha" | "catppuccin-macchiato" | "catppuccin-frappe" | "catppuccin-latte" => {
            vec!["comment", "variable.parameter"]
        }
        "vscode-dark-modern" | "vscode-2026-dark" | "vscode-2026-light" => Vec::new(),
        _ => panic!("no italics listed for the bundled theme {id}"),
    };
    names.sort_unstable();
    names
}

#[test]
fn each_bundled_theme_sets_its_italics() {
    for theme in bundled_themes() {
        let file = theme.file();
        let mut italic = Vec::new();
        for (name, value) in file.extensions.get("syntax_style").into_iter().flatten() {
            let style: FontStyle = (value.as_str())
                .and_then(|text| text.parse().ok())
                .unwrap_or_else(|| panic!("{}: {name} is not a font style", theme.id));
            if style.italic {
                italic.push(name.as_str());
            }
        }
        italic.sort_unstable();
        assert_eq!(italic, expected(theme.id), "{}", theme.id);
    }
}
