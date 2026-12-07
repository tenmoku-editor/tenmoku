//! The project tree's file and folder icons as a user's first window has
//! them, `workbench.icon_theme` at its default: dark and light, each
//! language with its own glyph in its family's tint: Rust, Go, TypeScript,
//! Python, HTML, TOML, a Makefile, a justfile, a Dockerfile, `.gitignore` and
//! Markdown; project files, `Cargo.toml`, `package.json` and `LICENSE`; and
//! folders by role, `src/` expanded, `tests/`, `target/`, `.github/` and
//! `node_modules/` closed; and a project role from build files, `core/`, a
//! Gradle module (its `build.gradle`), closed.

use gpui::{Pixels, Size, VisualTestAppContext, px, size};
use kiln_platform::screenshots::Result;

use crate::scenes::check_tree;

/// Tall enough for all of the tree's rows; the rest of the window is empty.
const ICONS_SIZE: Size<Pixels> = size(px(480.), px(640.));

const FILES: &[&str] = &[
    "src/main.rs",
    "src/main.go",
    "src/app.ts",
    "src/main.py",
    "src/index.html",
    "node_modules/.package-lock.json",
    "tests/smoke.rs",
    "target/.rustc_info.json",
    ".github/CODEOWNERS",
    "core/build.gradle",
    "Cargo.toml",
    "package.json",
    "LICENSE",
    "config.toml",
    "Makefile",
    "justfile",
    "Dockerfile",
    ".gitignore",
    "README.md",
];

/// Renders `file_icons_dark` and `file_icons_light`, `src/main.rs` revealed,
/// and compares them with their goldens, or rewrites the goldens. Returns
/// whether they both matched.
pub(crate) fn check(cx: &mut VisualTestAppContext) -> Result<bool> {
    check_tree(cx, "file_icons", ICONS_SIZE, FILES, "src/main.rs")
}
