//! `index.html`: one self-contained page, its style and script inline, its
//! images relative (`img/<id>.<theme>.png`), so the directory can be copied
//! anywhere unchanged.

use std::fmt::Write as _;

use crate::{Entry, Kind, Manifest, Theme};

const STYLE: &str = r#"
:root { color-scheme: dark; --bg: #16181d; --fg: #e6e6e6; --muted: #9aa0aa; --card: #20232a;
  --line: #333844; --accent: #7aa2f7; --warn: #e0af68; --warn-bg: #3b3222; --chip: #2b3040; }
body[data-theme="light"] { color-scheme: light; --bg: #f6f6f4; --fg: #1f2328; --muted: #5b616b;
  --card: #ffffff; --line: #d8dbe0; --accent: #2f5fd0; --warn: #8a5a00; --warn-bg: #fff2d6; --chip: #eef0f4; }
* { box-sizing: border-box; }
body { margin: 0; background: var(--bg); color: var(--fg);
  font: 14px/1.45 -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; }
header { position: sticky; top: 0; z-index: 1; display: flex; flex-wrap: wrap; gap: 12px;
  align-items: center; padding: 12px 16px; background: var(--bg); border-bottom: 1px solid var(--line); }
header h1 { margin: 0; font-size: 18px; }
header .count { color: var(--muted); margin: 0; flex: 1 1 auto; }
input[type="search"] { min-width: 0; flex: 0 1 280px; padding: 6px 10px; border-radius: 6px;
  border: 1px solid var(--line); background: var(--card); color: var(--fg); font: inherit; }
button { padding: 6px 12px; border-radius: 6px; border: 1px solid var(--line); background: var(--card);
  color: var(--fg); font: inherit; cursor: pointer; }
#problems { margin: 16px; padding: 12px 16px; border-radius: 8px; background: var(--warn-bg);
  border: 1px solid var(--warn); }
#problems h2 { margin: 0 0 8px; font-size: 15px; color: var(--warn); }
#problems ul { margin: 0; padding-left: 20px; }
#problems .known { color: var(--muted); }
main { display: grid; gap: 16px; padding: 16px; grid-template-columns: repeat(auto-fill, minmax(min(100%, 420px), 1fr)); }
.card { background: var(--card); border: 1px solid var(--line); border-radius: 8px; overflow: hidden;
  scroll-margin-top: 72px; }
.card:target { outline: 2px solid var(--accent); }
.card img { display: block; width: 100%; height: auto; aspect-ratio: 5 / 3; background: var(--line); }
.card .none { display: flex; align-items: center; justify-content: center; aspect-ratio: 5 / 3;
  color: var(--muted); background: var(--bg); }
.meta { padding: 10px 12px; }
.title { display: flex; flex-wrap: wrap; gap: 6px; align-items: center; }
.title h3 { margin: 0; font-size: 15px; margin-right: auto; }
.chip, .badge { font-size: 12px; padding: 1px 8px; border-radius: 999px; background: var(--chip); }
.badge { background: var(--warn-bg); color: var(--warn); border: 1px solid var(--warn); }
.badge.known { opacity: 0.7; }
.ext, .about { margin: 4px 0 0; color: var(--muted); overflow-wrap: anywhere; }
a { color: var(--accent); }
[hidden] { display: none !important; }
"#;

const SCRIPT: &str = r#"
(() => {
  const themes = JSON.parse(document.body.dataset.themes);
  let current = 0;
  const show = () => {
    const theme = themes[current];
    document.body.dataset.theme = theme;
    for (const card of document.querySelectorAll(".card")) {
      const img = card.querySelector("img");
      const none = card.querySelector(".none");
      const src = card.dataset[theme] || "";
      if (img) { img.hidden = !src; if (src) img.src = src; }
      if (none) none.hidden = !!src;
    }
    const toggle = document.getElementById("theme");
    if (toggle) toggle.textContent = themes[(current + 1) % themes.length];
  };
  const toggle = document.getElementById("theme");
  if (toggle) toggle.addEventListener("click", () => { current = (current + 1) % themes.length; show(); });
  const filter = document.getElementById("filter");
  filter.addEventListener("input", () => {
    const query = filter.value.trim().toLowerCase();
    let shown = 0;
    for (const card of document.querySelectorAll(".card")) {
      card.hidden = !!query && !card.dataset.search.includes(query);
      if (!card.hidden) shown++;
    }
    document.getElementById("shown").textContent = query ? `, ${shown} shown` : "";
  });
  show();
})();
"#;

/// The page for `manifest`: a card per language with its render in the
/// first theme, a button cycling the themes, a filter over names and
/// extensions, and the problems listed at the top, each card with one
/// badged.
pub fn render_index(manifest: &Manifest) -> String {
    let themes: Vec<&str> = manifest.themes.iter().map(|theme| theme.name()).collect();
    let native = (manifest.languages.iter())
        .filter(|entry| entry.kind == Kind::Native)
        .count();
    let total = manifest.languages.len();
    let mut out = String::new();
    out.push_str("<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
    out.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    out.push_str("<title>Language gallery</title>\n<style>");
    out.push_str(STYLE);
    out.push_str("</style>\n</head>\n");
    let themes_json = serde_json::to_string(&themes).expect("names serialize");
    let first = themes.first().copied().unwrap_or("dark");
    writeln!(
        out,
        "<body data-theme=\"{}\" data-themes=\"{}\">",
        escape(first),
        escape(&themes_json)
    )
    .unwrap();
    out.push_str("<header>\n<h1>Language gallery</h1>\n");
    writeln!(
        out,
        "<p class=\"count\">{total} languages: {native} native, {} WebAssembly<span id=\"shown\"></span></p>",
        total - native
    )
    .unwrap();
    out.push_str(
        "<input id=\"filter\" type=\"search\" placeholder=\"Filter by name or extension\" \
         aria-label=\"Filter by name or extension\">\n",
    );
    if themes.len() > 1 {
        writeln!(
            out,
            "<button id=\"theme\" type=\"button\" title=\"Switch theme\">{}</button>",
            escape(themes[1])
        )
        .unwrap();
    }
    out.push_str("</header>\n");
    problems(&mut out, manifest);
    out.push_str("<main>\n");
    for entry in &manifest.languages {
        card(&mut out, entry, &manifest.themes);
    }
    out.push_str("</main>\n<script>");
    out.push_str(SCRIPT);
    out.push_str("</script>\n</body>\n</html>\n");
    out
}

/// The list of every problem, each linking to its card.
fn problems(out: &mut String, manifest: &Manifest) {
    let count: usize = (manifest.languages.iter())
        .map(|entry| entry.problems.len())
        .sum();
    if count == 0 {
        return;
    }
    let known: usize = (manifest.languages.iter())
        .flat_map(|entry| &entry.problems)
        .filter(|problem| problem.known.is_some())
        .count();
    writeln!(
        out,
        "<section id=\"problems\">\n<h2>Problems: {count}, {known} known</h2>\n<ul>"
    )
    .unwrap();
    for entry in &manifest.languages {
        for problem in &entry.problems {
            write!(
                out,
                "<li><a href=\"#lang-{}\">{}</a>: {} — {}",
                escape(&entry.id),
                escape(&entry.name),
                problem.kind.name(),
                escape(&problem.detail)
            )
            .unwrap();
            if let Some(reason) = &problem.known {
                write!(
                    out,
                    " <span class=\"known\">(known: {})</span>",
                    escape(reason)
                )
                .unwrap();
            }
            out.push_str("</li>\n");
        }
    }
    out.push_str("</ul>\n</section>\n");
}

fn card(out: &mut String, entry: &Entry, themes: &[Theme]) {
    let suffixes: Vec<String> = (entry.extensions.iter())
        .map(|extension| format!(".{extension}"))
        .chain(entry.file_names.iter().cloned())
        .collect();
    let search = format!("{} {} {}", entry.id, entry.name, suffixes.join(" ")).to_lowercase();
    write!(
        out,
        "<article class=\"card\" id=\"lang-{}\" data-search=\"{}\"",
        escape(&entry.id),
        escape(&search)
    )
    .unwrap();
    for (theme, image) in &entry.images {
        write!(out, " data-{}=\"{}\"", theme.name(), escape(image)).unwrap();
    }
    out.push_str(">\n");
    let first = themes.first().and_then(|theme| entry.images.get(theme));
    let size = crate::SIZE;
    write!(
        out,
        "<img alt=\"{} sample\" loading=\"lazy\" width=\"{}\" height=\"{}\"",
        escape(&entry.name),
        size.width,
        size.height
    )
    .unwrap();
    match first {
        Some(image) => writeln!(out, " src=\"{}\">", escape(image)).unwrap(),
        None => out.push_str(" hidden>\n"),
    }
    let none = match entry.sample {
        Some(_) => "not rendered",
        None => "no sample",
    };
    writeln!(
        out,
        "<div class=\"none\"{}>{none}</div>",
        if first.is_some() { " hidden" } else { "" }
    )
    .unwrap();
    out.push_str("<div class=\"meta\">\n<div class=\"title\">");
    write!(out, "<h3>{}</h3>", escape(&entry.name)).unwrap();
    write!(out, "<span class=\"chip\">{}</span>", entry.kind.name()).unwrap();
    if !entry.problems.is_empty() {
        let all_known = entry.problems.iter().all(|problem| problem.known.is_some());
        let title: Vec<String> = (entry.problems.iter())
            .map(|problem| format!("{}: {}", problem.kind.name(), problem.detail))
            .collect();
        write!(
            out,
            "<span class=\"badge{}\" title=\"{}\">⚠ {}</span>",
            if all_known { " known" } else { "" },
            escape(&title.join("\n")),
            entry.problems.len()
        )
        .unwrap();
    }
    out.push_str("</div>\n");
    writeln!(out, "<p class=\"ext\">{}</p>", escape(&suffixes.join(" "))).unwrap();
    let mut about = Vec::new();
    if let Some(license) = &entry.license {
        about.push(escape(license));
    }
    if let Some(source) = &entry.source {
        about.push(format!(
            "<a href=\"{}\" rel=\"noopener\">source</a>",
            escape(source)
        ));
    }
    if !entry.packs.is_empty() {
        about.push(format!("pack: {}", escape(&entry.packs.join(", "))));
    }
    if !about.is_empty() {
        writeln!(out, "<p class=\"about\">{}</p>", about.join(" · ")).unwrap();
    }
    out.push_str("</div>\n</article>\n");
}

/// `text` safe in HTML text and in a double- or single-quoted attribute.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}
