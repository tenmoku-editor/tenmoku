// SPDX-License-Identifier: Apache-2.0

//! An item drawn through a host's [`StatusWidths`] keeps the widest width
//! it's been drawn at while its id and the active pane item stay, so an
//! item whose text narrows moves none of the others; another active item
//! lets the widths settle afresh (T2119 motion 5).

use gpui::{
    AppContext as _, Bounds, Context, Entity, IntoElement, ParentElement as _, Pixels, Render,
    SharedString, Styled as _, TestAppContext, VisualTestContext, Window, div,
};
use kiln_shell::{ItemId, StatusItem, StatusSide, status::StatusWidths};

/// What the cursor item says at the caret's first place and far down a
/// long file.
const SHORT: &str = "Ln 1, Col 1";
const LONG: &str = "Ln 10000, Col 120";

/// A view with the bar along its bottom, drawn through `widths` for the
/// active pane item `active`: on the left `cursor` then `after`, on the
/// right `before` then `cursor.right`, each cursor saying `cursor`.
struct Bench {
    widths: StatusWidths,
    active: Option<ItemId>,
    cursor: SharedString,
}

impl Render for Bench {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items = vec![
            StatusItem::new("cursor", StatusSide::Left, 0, self.cursor.clone()),
            StatusItem::new("after", StatusSide::Left, 1, "after"),
            StatusItem::new("before", StatusSide::Right, 0, "before"),
            StatusItem::new("cursor.right", StatusSide::Right, 1, self.cursor.clone()),
        ];
        self.widths.follow(self.active);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex_1())
            .child(self.widths.bar(items, cx))
    }
}

/// A pane item's ID, for the bench to follow.
fn item_id(cx: &mut VisualTestContext) -> ItemId {
    ItemId(cx.update(|_, cx| cx.new(|_| ()).entity_id()))
}

fn open(cx: &mut TestAppContext) -> (Entity<Bench>, &mut VisualTestContext) {
    let (bench, cx) = cx.add_window_view(|_, _| Bench {
        widths: StatusWidths::new(),
        active: None,
        cursor: SHORT.into(),
    });
    let active = item_id(cx);
    bench.update(cx, |bench, cx| {
        bench.active = Some(active);
        cx.notify();
    });
    cx.run_until_parked();
    (bench, cx)
}

fn say(bench: &Entity<Bench>, cursor: &str, cx: &mut VisualTestContext) {
    let cursor = SharedString::from(cursor.to_owned());
    bench.update(cx, |bench, cx| {
        bench.cursor = cursor;
        cx.notify();
    });
    cx.run_until_parked();
}

fn bounds(id: &str, cx: &mut VisualTestContext) -> Bounds<Pixels> {
    // `debug_bounds` takes a `&'static str`.
    cx.debug_bounds(format!("status-item:{id}").leak())
        .unwrap_or_else(|| panic!("{id} drawn"))
}

/// The two neighbours' bounds: `after`, right of the left cursor, and
/// `before`, left of the right one.
fn neighbours(cx: &mut VisualTestContext) -> (Bounds<Pixels>, Bounds<Pixels>) {
    (bounds("after", cx), bounds("before", cx))
}

#[gpui::test]
fn a_narrowing_item_keeps_its_widest_width_while_the_active_item_stays(
    cx: &mut TestAppContext,
) {
    let (bench, cx) = open(cx);
    let (after, before) = neighbours(cx);
    let short = bounds("cursor", cx).size.width;

    // Growing moves its neighbours, once.
    say(&bench, LONG, cx);
    let (after_long, before_long) = neighbours(cx);
    let long = bounds("cursor", cx).size.width;
    assert!(long > short, "{long:?} > {short:?}");
    assert!(after_long.left() > after.left(), "{after_long:?} {after:?}");
    assert!(before_long.left() < before.left(), "{before_long:?} {before:?}");
    let widths = bench.read_with(cx, |bench, _| bench.widths.clone());
    assert_eq!(widths.width("cursor"), Some(long));

    // Narrowing again moves nothing else: the item keeps its slot.
    say(&bench, SHORT, cx);
    assert_eq!(neighbours(cx), (after_long, before_long));
    assert_eq!(bounds("cursor", cx).size.width, short);
    let slot = cx.debug_bounds("status-slot:cursor").expect("drawn");
    assert_eq!(slot.size.width, long);
    assert_eq!(widths.width("cursor"), Some(long));

    // And again, back and forth.
    say(&bench, LONG, cx);
    assert_eq!(neighbours(cx), (after_long, before_long));
    say(&bench, SHORT, cx);
    assert_eq!(neighbours(cx), (after_long, before_long));
}

#[gpui::test]
fn another_active_item_lets_the_widths_settle_afresh(cx: &mut TestAppContext) {
    let (bench, cx) = open(cx);
    let (after, before) = neighbours(cx);
    say(&bench, LONG, cx);
    say(&bench, SHORT, cx);
    assert_ne!(neighbours(cx), (after, before));

    let other = item_id(cx);
    bench.update(cx, |bench, cx| {
        bench.active = Some(other);
        cx.notify();
    });
    cx.run_until_parked();
    // Drawn at the text's own width again.
    assert_eq!(neighbours(cx), (after, before));
    let widths = bench.read_with(cx, |bench, _| bench.widths.clone());
    assert_eq!(widths.width("cursor"), Some(bounds("cursor", cx).size.width));

    // No active item is another again.
    say(&bench, LONG, cx);
    say(&bench, SHORT, cx);
    bench.update(cx, |bench, cx| {
        bench.active = None;
        cx.notify();
    });
    cx.run_until_parked();
    assert_eq!(neighbours(cx), (after, before));
}
