// SPDX-License-Identifier: Apache-2.0

//! The panel's view: a bar with what was found and Refresh, or the scan's progress and Cancel,
//! over a tree of the files with items. A file's items are in the tree only while it is expanded,
//! so a big tree stays small; the host asks for the rest with `expanded`.

use std::collections::BTreeSet;

use crate::fastedit::editor::panels::{
    ButtonNode, ListNode, Node, NodeKind, TextNode, Tone, TreeItemNode, View,
};
use crate::todos_core::{FileKey, Kind, Results, keyword_of, kind_of};

/// The bar, which a job replaces as it goes ([`bar`]).
pub const BAR: &str = "bar";
pub const REFRESH: &str = "refresh";
pub const CANCEL: &str = "cancel";

/// The most rows of the tree, well under a view's 10,000 nodes.
const MAX_ROWS: usize = 3_000;
/// The most bytes of text in the tree, half of a view's.
const MAX_TEXT: usize = 512 << 10;
/// The most characters of a path shown: its end.
const MAX_PATH_CHARS: usize = 400;

/// What the bar says and offers.
pub enum Bar<'a> {
    /// Nothing under way.
    Idle { text: &'a str, tone: Tone },
    /// A scan is: what it has done so far.
    Scanning(&'a str),
    /// A scan was asked to stop.
    Cancelling,
    /// There is nothing to scan.
    NoRoots,
}

/// A tree built a node at a time, as the flat arena the host takes.
struct Tree(Vec<Node>);

impl Tree {
    fn new(id: &str, root: NodeKind) -> Self {
        let id = id.to_owned();
        Self(vec![Node {
            id,
            kind: root,
            children: Vec::new(),
        }])
    }

    /// Adds `kind` as the last child of node `parent`; its index.
    fn add(&mut self, parent: u32, id: &str, kind: NodeKind) -> u32 {
        let index = self.0.len() as u32;
        self.0.push(Node {
            id: id.to_owned(),
            kind,
            children: Vec::new(),
        });
        self.0[parent as usize].children.push(index);
        index
    }

    fn text(&mut self, parent: u32, id: &str, text: &str, tone: Tone) {
        let text = TextNode {
            text: text.to_owned(),
            tone,
            mono: false,
            wrap: true,
        };
        self.add(parent, id, NodeKind::Text(text));
    }

    fn button(&mut self, parent: u32, id: &str, label: &str, icon: &str, enabled: bool) {
        let button = ButtonNode {
            label: label.to_owned(),
            icon: Some(icon.to_owned()),
            command: None,
            enabled,
        };
        self.add(parent, id, NodeKind::Button(button));
    }

    /// The bar's nodes, under `row`.
    fn bar(&mut self, row: u32, bar: &Bar) {
        match bar {
            Bar::Idle { text, tone } => {
                self.text(row, "status", text, *tone);
                self.button(row, REFRESH, "Refresh", "refresh-cw", true);
            }
            Bar::Scanning(text) => {
                self.text(row, "status", text, Tone::Muted);
                self.button(row, CANCEL, "Cancel", "square", true);
            }
            Bar::Cancelling => {
                self.text(row, "status", "Cancelling the scan…", Tone::Muted);
                self.button(row, CANCEL, "Cancel", "square", false);
            }
            Bar::NoRoots => {
                let text = "Open and trust a folder to list its TODOs.";
                self.text(row, "status", text, Tone::Muted);
            }
        }
    }
}

/// The bar on its own, to patch the panel's with.
pub fn bar(bar: &Bar) -> View {
    let mut tree = Tree::new(BAR, NodeKind::Column);
    tree.bar(0, bar);
    View { nodes: tree.0 }
}

/// The panel: `bar` over `results`, the files in `expanded` showing their items.
pub fn panel(
    bar: &Bar,
    results: Option<&Results>,
    expanded: &BTreeSet<u64>,
    note: Option<&str>,
) -> View {
    let mut tree = Tree::new("root", NodeKind::Column);
    let row = tree.add(0, BAR, NodeKind::Column);
    tree.bar(row, bar);
    if let Some(note) = note {
        tree.text(0, "note", note, Tone::Warning);
    }
    let Some(results) = results.filter(|results| !results.is_empty()) else {
        return View { nodes: tree.0 };
    };
    let list = ListNode {
        label: "TODOs by file".to_owned(),
        multi_select: false,
    };
    let list = tree.add(0, "results", NodeKind::List(list));
    let several = several_roots(results);
    let (mut rows, mut text) = (0, 0);
    let mut hidden = 0;
    let total = results.files().len();
    for (ix, (key, file)) in results.files().enumerate() {
        let name = path_shown(key, several);
        let count = count(file.items.len(), "item");
        if rows == MAX_ROWS || text + name.len() > MAX_TEXT {
            hidden = total - ix;
            break;
        }
        rows += 1;
        text += name.len() + count.len() + 64;
        let open = expanded.contains(&file.id);
        let item = TreeItemNode {
            label: name,
            icon: Some("file".to_owned()),
            expandable: true,
            expanded: open,
            detail: Some(count),
            tone: Tone::Normal,
        };
        let parent = tree.add(list, &format!("{}", file.id), NodeKind::TreeItem(item));
        if !open {
            continue;
        }
        let kept = (MAX_ROWS - rows).min(file.items.len());
        for (at, item) in file.items.iter().enumerate() {
            if at == kept || text + item.hit.label.len() > MAX_TEXT {
                more(&mut tree, parent, file.items.len() - at, "item");
                break;
            }
            rows += 1;
            text += item.hit.label.len() + 64;
            let row = TreeItemNode {
                label: item.hit.label.clone(),
                icon: None,
                expandable: false,
                expanded: false,
                detail: Some(format!("line {}", item.hit.line + 1)),
                tone: tone(kind_of(keyword_of(&item.hit.label))),
            };
            tree.add(parent, &format!("{}", item.id), NodeKind::TreeItem(row));
        }
    }
    if hidden > 0 {
        more(&mut tree, list, hidden, "file");
    }
    View { nodes: tree.0 }
}

/// A row saying `hidden` more `what`s of `parent`'s aren't shown.
fn more(tree: &mut Tree, parent: u32, hidden: usize, what: &str) {
    let row = TreeItemNode {
        label: format!("{} more not shown", count(hidden, what)),
        icon: None,
        expandable: false,
        expanded: false,
        detail: None,
        tone: Tone::Muted,
    };
    let id = format!("more-{}", tree.0[parent as usize].id);
    tree.add(parent, &id, NodeKind::TreeItem(row));
}

/// `n` `what`s, as text.
pub fn count(n: usize, what: &str) -> String {
    match n {
        1 => format!("1 {what}"),
        n => format!("{n} {what}s"),
    }
}

fn several_roots(results: &Results) -> bool {
    let mut roots = results.files().map(|(key, _)| &key.root);
    let first = roots.next();
    roots.any(|root| Some(root) != first)
}

/// `key`'s path as shown, under its project's name where there are several, cut to its end.
fn path_shown(key: &FileKey, several: bool) -> String {
    let root = key.root.trim_end_matches('/').rsplit('/').next();
    let path = match root.filter(|_| several) {
        Some(root) => format!("{root}/{}", key.path),
        None => key.path.clone(),
    };
    let chars = path.chars().count();
    (path.chars().skip(chars.saturating_sub(MAX_PATH_CHARS)))
        .map(|c| if c.is_control() { '\u{fffd}' } else { c })
        .collect()
}

fn tone(kind: Kind) -> Tone {
    match kind {
        Kind::Todo => Tone::Accent,
        Kind::Fix => Tone::Error,
        Kind::Hack | Kind::Perf => Tone::Warning,
        Kind::Test => Tone::Success,
        Kind::Note => Tone::Muted,
        Kind::Other => Tone::Normal,
    }
}
