// SPDX-License-Identifier: Apache-2.0

//! `kiln::model::persist` writes through a temporary file of its own, never the fixed
//! `<file>.tmp` that another save of the same file could be holding.

use std::fs;

use gpui::TestAppContext;
use kiln::{
    model::{
        self,
        persist::{StateDir, persist},
    },
    serde::{Deserialize, Serialize},
};

#[derive(Default, Serialize, Deserialize)]
#[serde(crate = "kiln::serde")]
struct Recent {
    items: Vec<String>,
}

#[gpui::test]
fn two_saves_at_once_do_not_share_a_temp(cx: &mut TestAppContext) {
    let dir = tempfile::tempdir().unwrap();
    // What a save of the same file in flight would be holding under the old fixed name.
    let other = dir.path().join("recent.json.tmp");
    fs::write(&other, "the other save, half written").unwrap();

    cx.update(|cx| {
        cx.set_global(StateDir(dir.path().to_owned()));
        persist::<Recent>(cx, "recent");
        model::update::<Recent, _>(cx, |m, _| m.items.push("a".into()));
        cx.shutdown();
    });

    let saved: Recent = serde_json::from_slice(&fs::read(dir.path().join("recent.json")).unwrap())
        .expect("what's saved parses");
    assert_eq!(saved.items, ["a"]);
    assert_eq!(
        fs::read_to_string(&other).expect("the other save's temp is still there"),
        "the other save, half written"
    );
}
