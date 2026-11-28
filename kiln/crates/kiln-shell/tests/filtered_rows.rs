// SPDX-License-Identifier: Apache-2.0

//! A delegate's rows filtered by subsequence ([`FilteredRows`]), and the
//! picker told of new matches once its update is done
//! ([`Picker::defer_matches_updated`]).

use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, App, Context, IntoElement as _, ParentElement as _, SharedString, TestAppContext,
    Window,
};
use kiln_shell::{FilteredRows, Picker, PickerDelegate, fuzzy::subsequence};
use kiln_ui::UiTheme;

/// The labels of `filtered`'s matching rows.
fn labels(filtered: &FilteredRows<&'static str>) -> Vec<&'static str> {
    (0..filtered.matches().len()).map(|ix| *filtered.row(ix)).collect()
}

#[test]
fn refilter_keeps_matching_rows_in_row_order_with_char_indices() {
    let mut filtered = FilteredRows::new(vec!["banana", "cab", "abc", "épée"]);
    filtered.refilter("ab", |row| row);
    assert_eq!(filtered.matches(), [(1, vec![1, 2]), (2, vec![0, 1])]);
    assert_eq!(labels(&filtered), ["cab", "abc"]);
    // Char indices, not bytes.
    filtered.refilter("pé", |row| row);
    assert_eq!(filtered.matches(), [(3, vec![1, 2])]);
}

#[test]
fn an_empty_query_matches_every_row() {
    let mut filtered = FilteredRows::new(vec!["one", "two", ""]);
    assert!(filtered.matches().is_empty(), "nothing matches until refiltered");
    filtered.refilter("", |row| row);
    assert_eq!(
        filtered.matches(),
        [(0, vec![]), (1, vec![]), (2, vec![])]
    );
    // As rows matched from the start are.
    let all = FilteredRows::all(vec!["one", "two", ""]);
    assert_eq!(all.matches(), filtered.matches());
}

#[test]
fn case_is_ignored_including_multi_char_lowercase() {
    let mut filtered = FilteredRows::new(vec!["README", "İstanbul", "other"]);
    filtered.refilter("rEaD", |row| row);
    assert_eq!(filtered.matches(), [(0, vec![0, 1, 2, 3])]);
    // `İ` lowercases to `i` and a combining dot: either matches it, once.
    filtered.refilter("İs", |row| row);
    assert_eq!(filtered.matches(), [(1, vec![0, 1])]);
    filtered.refilter("is", |row| row);
    assert_eq!(filtered.matches(), [(1, vec![0, 1])]);
}

/// The toolbar picker's matching, as it was written before it moved here.
fn toolbar_matched(query: &str, labels: &[&str]) -> Vec<(usize, Vec<usize>)> {
    let query: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    (0..labels.len())
        .filter_map(|row| Some((row, subsequence(&query, labels[row])?)))
        .collect()
}

#[test]
fn subsequence_matches_what_the_toolbar_picker_matched() {
    let labels = ["Split Right", "split down", "Close Tab", "İçerik", "a\u{307}b"];
    let mut filtered = FilteredRows::new(labels.to_vec());
    for query in ["", "s", "SD", "spl r", "ct", "i\u{307}ç", "İ", "ab", "zz"] {
        filtered.refilter(query, |row| row);
        assert_eq!(
            filtered.matches(),
            toolbar_matched(query, &labels),
            "query {query:?}"
        );
    }
    assert_eq!(subsequence(&['s', 'r'], "Split Right"), Some(vec![0, 6]));
    assert_eq!(subsequence(&['x'], "Split Right"), None);
}

/// Words matched as the query changes.
struct Words {
    rows: FilteredRows<&'static str>,
}

impl PickerDelegate for Words {
    fn update_matches(&mut self, query: String, cx: &mut Context<Picker<Self>>) {
        self.rows.refilter(&query, |row| row);
        Picker::defer_matches_updated(cx, true);
    }

    fn match_count(&self) -> usize {
        self.rows.matches().len()
    }

    fn match_id(&self, ix: usize) -> SharedString {
        (*self.rows.row(ix)).into()
    }

    fn render_match(&self, ix: usize, _: bool, _: &App) -> AnyElement {
        gpui::div()
            .child(*self.rows.row(ix))
            .into_any_element()
    }

    fn match_label(&self, ix: usize, _: &App) -> SharedString {
        (*self.rows.row(ix)).into()
    }

    fn confirm(&mut self, _: usize, _: &mut Window, _: &mut Context<Picker<Self>>) -> bool {
        true
    }

    fn dismissed(&mut self, _: &mut Window, _: &mut Context<Picker<Self>>) {}
}

#[gpui::test]
fn matches_updated_is_deferred_out_of_the_update(cx: &mut TestAppContext) {
    cx.update(kiln_shell::register);
    let words = Words {
        rows: FilteredRows::new(vec!["apple", "apricot", "banana", "grape"]),
        };
    let (picker, cx) = cx.add_window_view(|_, cx| {
        let placeholder = kiln_l10n::Text::verbatim("Find a word");
        Picker::new(words, placeholder, UiTheme::default_dark(), cx)
    });
    cx.update(|window, cx| picker.update(cx, |picker, cx| picker.show(window, cx)));
    cx.run_until_parked();
    picker.update(cx, |picker, cx| picker.select(3, cx));

    // A new query selects its first match, but not while the update that
    // matched it is still going on.
    picker.update(cx, |picker, cx| {
        picker.delegate.update_matches("ap".into(), cx);
        assert_eq!(picker.selected(), 3);
    });
    picker.read_with(cx, |picker, _| {
        assert_eq!(picker.delegate.match_count(), 3);
        assert_eq!(picker.selected(), 0);
    });

    // A delegate's own step runs after the update, the matches updated.
    let ran = Rc::new(Cell::new(false));
    picker.update(cx, |picker, cx| {
        picker.delegate.update_matches("a".into(), cx);
        let then = ran.clone();
        Picker::defer_matches_updated_then(cx, false, move |picker, cx| {
            then.set(picker.selected() == 0);
            picker.select(2, cx);
        });
        assert!(!ran.get());
    });
    assert!(ran.get(), "ran after the first match was selected");
    picker.read_with(cx, |picker, _| assert_eq!(picker.selected(), 2));
}
