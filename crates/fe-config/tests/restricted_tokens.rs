//! Restricted Mode's tokens (T2397): the `restricted` group, which Kiln Dark,
//! Kiln Light and every kiln theme Tenmoku bundles set, held to its floors
//! on every ground each token is drawn on, at normal contrast, under
//! Increase Contrast and with a theme's colour-blind tables laid over it.
//! Contrast is WCAG 2's, from relative luminance; distance is OKLab's.

use std::{fs, path::Path};

use fe_config::theme::{EXTENSIONS, color_blind};
use kiln_core::theme::{
    Color, Contrast, DARK_SOURCE, LIGHT_SOURCE, Rule, ThemeData, ThemeFile, Tokens, contrast_ratio,
    oklab, over, rule,
};

/// The group's tokens.
const RESTRICTED: [&str; 4] = [
    "restricted.ground",
    "restricted.text",
    "restricted.icon",
    "restricted.border",
];

/// How strongly kiln-ui's tree rows tint a row a drop would go in, as the
/// project tree's root row is: `state.drop_target` at this opacity
/// (kiln-ui's `TreeRow::drop_color`).
const DROP_TINT: f32 = 0.2;

/// Each theme file's name and source: Kiln Dark's and Kiln Light's, then
/// every kiln theme file under `themes/`, by file name. Tenmoku Dark and
/// Light, which have only Tenmoku's tables, take the bases' tokens.
fn sources() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
    let mut paths: Vec<_> = (fs::read_dir(&dir).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    paths.sort();
    let mut sources = vec![
        ("dark.toml".to_owned(), DARK_SOURCE.to_owned()),
        ("light.toml".to_owned(), LIGHT_SOURCE.to_owned()),
    ];
    for path in paths {
        let source = fs::read_to_string(&path).unwrap();
        let table: toml::Table = source.parse().unwrap();
        if table.contains_key("kiln_theme") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            sources.push((name, source));
        }
    }
    sources
}

/// Kiln Dark, Kiln Light and every theme under `themes/`, as Tenmoku
/// loads them.
fn themes() -> Vec<ThemeData> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
    let mut paths: Vec<_> = (fs::read_dir(&dir).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "toml"))
        .collect();
    paths.sort();
    let mut themes = vec![ThemeData::dark().clone(), ThemeData::light().clone()];
    for path in paths {
        let (file, diagnostics) = ThemeFile::load(&path, EXTENSIONS);
        assert_eq!(diagnostics, [], "{}", path.display());
        themes.push(ThemeData::from_file(&file.unwrap()));
    }
    assert!(
        themes.iter().any(|theme| theme.name == "Kohiki"),
        "Kohiki is bundled"
    );
    themes
}

/// `color` drawn over `ground`, against it.
fn ratio(color: Color, ground: Color) -> f32 {
    contrast_ratio(over(color, ground), ground)
}

fn oklab_distance(a: Color, b: Color) -> f64 {
    let (a, b) = (oklab(a), oklab(b));
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

/// The least contrast each mark must have on its grounds.
struct Floors {
    text: f32,
    icon: f32,
    border: f32,
}

const NORMAL: Floors = Floors {
    text: 4.5,
    icon: 3.0,
    border: 3.0,
};

/// Under [`Contrast::High`]: WCAG's AAA for the label, AA for the marks.
const HIGH: Floors = Floors {
    text: 7.0,
    icon: 4.5,
    border: 4.5,
};

/// Every way `tokens` falls short of `floors`, naming the theme, the token
/// and the ground. The grounds are listed here, each opaque over the
/// window's background, rather than taken from kiln-core.
fn shortfalls(name: &str, tokens: &Tokens, floors: &Floors) -> Vec<String> {
    let background = over(tokens.surface.background, Color::rgb(0));
    let chrome = over(tokens.surface.chrome, background);
    let panel = over(tokens.surface.panel, background);
    let ground = over(tokens.restricted.ground, chrome);
    let hovered = over(tokens.state.hover, ground);
    let drop = tokens.state.drop_target;
    let tint = drop.with_alpha((f32::from(drop.a()) * DROP_TINT).round() as u8);
    let drop_row = over(tint, panel);
    let restricted = &tokens.restricted;
    let checks = [
        ("text", restricted.text, "the ground", ground, floors.text),
        (
            "text",
            restricted.text,
            "a hovered chip",
            hovered,
            floors.text,
        ),
        ("icon", restricted.icon, "the ground", ground, floors.icon),
        ("icon", restricted.icon, "surface.panel", panel, floors.icon),
        (
            "icon",
            restricted.icon,
            "the root row's drop tint",
            drop_row,
            floors.icon,
        ),
        (
            "border",
            restricted.border,
            "surface.chrome",
            chrome,
            floors.border,
        ),
        (
            "border",
            restricted.border,
            "the ground",
            ground,
            floors.border,
        ),
    ];
    let mut shortfalls: Vec<String> = (checks.into_iter())
        .filter_map(|(token, color, on, ground, floor)| {
            let ratio = ratio(color, ground);
            (ratio < floor).then(|| {
                format!("{name}: restricted.{token} {ratio:.2}:1 on {on}, under {floor}:1")
            })
        })
        .collect();
    let distance = oklab_distance(ground, chrome);
    if distance < 0.05 {
        shortfalls.push(format!(
            "{name}: restricted.ground {distance:.3} from surface.chrome in OKLab, under 0.05"
        ));
    }
    shortfalls
}

#[test]
fn every_bundled_theme_sets_the_restricted_tokens() {
    // A theme that sets none still gets a band: each token's rule.
    assert_eq!(
        rule("restricted.ground"),
        Some(Rule::Mix("surface.chrome", "status.warning", 0.22))
    );
    assert_eq!(rule("restricted.text"), Some(Rule::Same("text.primary")));
    assert_eq!(rule("restricted.icon"), Some(Rule::Same("status.warning")));
    assert_eq!(
        rule("restricted.border"),
        Some(Rule::Same("status.warning"))
    );

    let sources = sources();
    let names: Vec<&str> = sources.iter().map(|(name, _)| name.as_str()).collect();
    assert!(names.len() >= 14, "the kiln theme files: {names:?}");
    assert!(names.contains(&"kohiki.toml"), "{names:?}");
    for (name, source) in &sources {
        let (file, diagnostics) = ThemeFile::parse(Path::new(name), source, EXTENSIONS);
        assert_eq!(diagnostics, [], "{name}");
        let file = file.unwrap();
        for key in RESTRICTED {
            assert!(file.tokens.contains_key(key), "{name} sets {key}");
        }
    }
}

#[test]
fn restricted_tokens_meet_the_floors() {
    let shortfalls: Vec<String> = (themes().iter())
        .flat_map(|theme| shortfalls(&theme.name, &theme.tokens, &NORMAL))
        .collect();
    assert_eq!(shortfalls, [] as [String; 0]);
}

#[test]
fn restricted_tokens_meet_the_floors_with_increase_contrast() {
    let mut all = Vec::new();
    for theme in themes() {
        let high = theme.high_contrast();
        assert_eq!(high.contrast, Contrast::High, "{}", theme.name);
        assert_eq!(
            high.tokens.restricted.ground, theme.tokens.restricted.ground,
            "{}: the ground stays",
            theme.name
        );
        all.extend(shortfalls(&theme.name, &high.tokens, &HIGH));
    }
    assert_eq!(all, [] as [String; 0]);
}

#[test]
fn restricted_tokens_meet_the_floors_with_colour_blind_tables() {
    let mut all = Vec::new();
    let mut carrying = 0;
    for theme in themes() {
        if theme.extension("color_blind").is_some() {
            carrying += 1;
        }
        let (swapped, warnings) = color_blind(&theme);
        assert_eq!(warnings, [] as [String; 0], "{}", theme.name);
        let name = format!("{} (colour-blind)", theme.name);
        all.extend(shortfalls(&name, &swapped.tokens, &NORMAL));
        let high = swapped.high_contrast();
        all.extend(shortfalls(&name, &high.tokens, &HIGH));
    }
    // Yohen, Hakuji and Kohiki carry the tables.
    assert!(carrying >= 3, "{carrying} themes carry colour-blind tables");
    assert_eq!(all, [] as [String; 0]);
}
