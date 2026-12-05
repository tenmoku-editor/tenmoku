// SPDX-License-Identifier: Apache-2.0

//! [`TintedIcons`] draws the names the grammar batch (Pug, Helm, Puppet,
//! Tcl, Jsonnet, SSH config and Objective-C++) will claim, ahead of their
//! grammars.

use crate::{Icon, IconRef, IconSet, TintedIcons, file_icons_tinted::*};

#[test]
fn batch_grammar_names_get_their_glyph_and_tint() {
    let cases = [
        ("x.pug", Icon::Braces, WEB),
        ("x.jade", Icon::Braces, WEB),
        ("_helpers.tpl", Icon::Braces, WEB),
        ("x.tpl", Icon::Braces, WEB),
        ("site.pp", Icon::SlidersHorizontal, CONFIG),
        ("x.tcl", Icon::FileTerminal, SCRIPT),
        ("x.tm", Icon::FileTerminal, SCRIPT),
        ("x.tk", Icon::FileTerminal, SCRIPT),
        ("x.jsonnet", Icon::SlidersHorizontal, CONFIG),
        ("x.libsonnet", Icon::SlidersHorizontal, CONFIG),
        ("ssh_config", Icon::FileKey, CONFIG),
        ("x.mm", Icon::Apple, CODE),
        // Pascal keeps its glyph without `.pp`.
        ("x.pas", Icon::Calculator, CODE),
    ];
    for (file, glyph, tint) in cases {
        assert!(!matches!(glyph, Icon::File | Icon::FileCode), "{file}");
        assert_ne!(tint, DEFAULT, "{file}");
        assert_eq!(
            TintedIcons.file(file),
            IconRef::Tinted(glyph, tint),
            "{file}"
        );
    }
}
