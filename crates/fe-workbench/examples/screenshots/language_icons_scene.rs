//! The glyphs the grammars' languages added to the default icon set,
//! `workbench.icon_theme = "tenmoku"`, in a project tree, dark and light: a
//! file for each new mark (Angular, GraphQL, Prisma, Bicep's Azure, Verse's
//! Fortnite, the Ada, D, Lean, Typst and Wolfram monograms, Objective-C's
//! apple, Fortran, GDScript, Nim, COBOL, Fluent, Rego, HTTP and Pascal) and
//! one for each family (Template, Lisp, Shader/GPU, Hardware, Low-level,
//! BASIC and Diagram). The marks and the families are a scene each, so each
//! tree fits the 1x CI runner's screen.

use gpui::{Pixels, Size, VisualTestAppContext, px, size};
use kiln_platform::screenshots::Result;

use crate::scenes::check_tree;

/// Tall enough for all of either tree's rows. No taller: macOS shrinks a window
/// that doesn't fit the screen, and the CI runner's is short.
const SIZE: Size<Pixels> = size(px(480.), px(640.));

/// The new marks' files, one row each.
const MARKS: &[&str] = &[
    "app.component.html",
    "schema.graphql",
    "schema.prisma",
    "main.bicep",
    "island.verse",
    "main.adb",
    "app.d",
    "Main.lean",
    "doc.typ",
    "init.wl",
    "app.m",
    "main.f90",
    "player.gd",
    "main.nim",
    "payroll.cob",
    "en.ftl",
    "policy.rego",
    "api.http",
    "unit.pas",
];

/// The families' files, one row each.
const FAMILIES: &[&str] = &[
    "page.jinja",
    "core.clj",
    "shade.wgsl",
    "top.sv",
    "boot.s",
    "macros.bas",
    "flow.mmd",
];

/// Renders each scene and compares it with its golden, or rewrites the golden.
/// Returns whether they all matched.
pub(crate) fn check(cx: &mut VisualTestAppContext) -> Result<bool> {
    let marks = check_tree(cx, "language_icons", SIZE, MARKS, "schema.graphql")?;
    let families = check_tree(cx, "language_icons_families", SIZE, FAMILIES, "page.jinja")?;
    Ok(marks && families)
}
