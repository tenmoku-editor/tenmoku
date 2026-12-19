//! Which captures each bundled theme draws italic or cursive in its own
//! `[syntax_style]` table.

use fe_config::{FontStyle, themes::bundled_themes};

/// The short names the house themes draw cursive.
const CURSIVE: [&str; 4] = ["attribute", "label", "type.parameter", "variable.builtin"];

/// The names `id`'s table sets italic and cursive, each sorted.
fn expected(id: &str) -> (Vec<&'static str>, Vec<&'static str>) {
    let (mut italic, cursive) = match id {
        "tenmoku-dark" | "tenmoku-light" | "tenmoku-ember" | "yohen" | "hakuji" | "kohiki" => {
            (vec!["comment", "variable.parameter"], CURSIVE.to_vec())
        }
        "vscode-monokai" => (vec!["type.builtin", "variable.parameter"], Vec::new()),
        "catppuccin-mocha" | "catppuccin-macchiato" | "catppuccin-frappe" | "catppuccin-latte" => {
            (vec!["comment", "variable.parameter"], Vec::new())
        }
        "vscode-dark-modern" | "vscode-2026-dark" | "vscode-2026-light" => Default::default(),
        _ => panic!("no italics listed for the bundled theme {id}"),
    };
    italic.sort_unstable();
    (italic, cursive)
}

#[test]
fn each_bundled_theme_sets_its_italics() {
    for theme in bundled_themes() {
        let file = theme.file();
        let (mut italic, mut cursive) = (Vec::new(), Vec::new());
        for (name, value) in file.extensions.get("syntax_style").into_iter().flatten() {
            let style: FontStyle = (value.as_str())
                .and_then(|text| text.parse().ok())
                .unwrap_or_else(|| panic!("{}: {name} is not a font style", theme.id));
            if style.italic {
                italic.push(name.as_str());
            }
            if style.cursive {
                cursive.push(name.as_str());
            }
        }
        italic.sort_unstable();
        cursive.sort_unstable();
        assert_eq!((italic, cursive), expected(theme.id), "{}", theme.id);
    }
}
