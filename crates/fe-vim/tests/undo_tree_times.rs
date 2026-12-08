//! `:earlier` and `:later` by time and by write over an undo tree of several
//! branches, through a fake clock on the buffer, and walks that meet another
//! origin's edit. Each answer is nvim 0.12.6's (`nvim --clean --headless`,
//! the text set with `undolevels` at -1, keys through
//! `nvim_feedkeys(keys, 'xt')`, `vim.uv.sleep` between changes for the
//! seconds, `:w` for a save), written out at each test as keys, then the
//! text and the cursor (row, byte column) nvim left.
//! tests/ex_earlier_later.rs has histories with one branch.

use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use fe_buffer::Origin;
use fe_command::{Actor, Invocation, Source};
use fe_vim::HeadlessVim;

const TEXT: &str = "abc\ndef\nghi";

/// A whole second, so nvim's seconds and fe-buffer's milliseconds agree.
const START: u64 = 1_700_000_000_000;

/// Two branches, by the clock: change 1 (`x`) at 0 s, 2 (`jx`) at 3 s and 3
/// (`jx`) at 6 s, then `uu` back to 1 and a branch from there, 4 (`jjx`) at
/// 9 s and 5 (`k$x`) at 12 s.
///
/// ```text
/// 0 ─ 1 ┬ 2 ─ 3        "bc\nef\nghi", "bc\nef\nhi"
///       └ 4 ─ 5        "bc\ndef\nhi", "bc\nde\nhi"
/// ```
fn two_branches() -> HeadlessVim {
    let now = Arc::new(AtomicU64::new(START));
    let mut vim = HeadlessVim::new(TEXT, (0, 0));
    let clock = now.clone();
    vim.model_mut()
        .buffer_mut()
        .set_clock(move || clock.load(Ordering::Relaxed));
    for (at, keys) in [(0, "x"), (3, "jx"), (6, "jxuu"), (9, "jjx"), (12, "k$x")] {
        now.store(START + at * 1000, Ordering::Relaxed);
        vim.feed(keys).unwrap();
    }
    assert_eq!(vim.text(), "bc\nde\nhi");
    vim
}

/// Feeds each ex line in turn, checking the text and cursor after it, and
/// that it didn't fail or say anything.
fn walks(vim: &mut HeadlessVim, steps: &[(&str, &str, (u32, usize))]) {
    for &(keys, text, cursor) in steps {
        vim.feed(keys).unwrap();
        assert!(!vim.state().failed(), "{keys}");
        assert_eq!((vim.text(), vim.cursor()), (text.to_string(), cursor), "{keys}");
    }
}

#[test]
fn earlier_by_time_reaches_an_abandoned_branch() {
    // nvim: x, sleep 3 s, jx, sleep 3 s, jx uu, sleep 3 s, jjx, sleep 3 s,
    // k$x, then:
    //   :earlier 6s   bc|ef|ghi    1,0  (change 2's state, its branch left)
    //   :later 4s     bc|ef|hi     2,0
    //   :earlier 3s   bc|def|ghi   1,0
    //   :later 20s    bc|de|hi     1,1  (back on the newest branch)
    let mut vim = two_branches();
    walks(
        &mut vim,
        &[
            (":earlier 6s<CR>", "bc\nef\nghi", (1, 0)),
            (":later 4s<CR>", "bc\nef\nhi", (2, 0)),
            (":earlier 3s<CR>", "bc\ndef\nghi", (1, 0)),
            (":later 20s<CR>", "bc\nde\nhi", (1, 1)),
        ],
    );
}

#[test]
fn later_by_time_across_branches() {
    // nvim, the same tree, then:
    //   :undo 2       bc|ef|ghi    1,0
    //   :later 6s     bc|def|hi    2,0  (change 4, on the other branch)
    //   :earlier 10s  abc|def|ghi  0,0
    //   :later 2s     bc|ef|ghi    1,0
    //   g-            bc|def|ghi   1,0
    //   g-            abc|def|ghi  0,0
    let mut vim = two_branches();
    walks(
        &mut vim,
        &[
            (":undo 2<CR>", "bc\nef\nghi", (1, 0)),
            (":later 6s<CR>", "bc\ndef\nhi", (2, 0)),
            (":earlier 10s<CR>", TEXT, (0, 0)),
            (":later 2s<CR>", "bc\nef\nghi", (1, 0)),
            ("g-", "bc\ndef\nghi", (1, 0)),
            ("g-", TEXT, (0, 0)),
        ],
    );
}

#[test]
fn writes_on_an_abandoned_branch_count() {
    // nvim: x :w jx :w u $x, then:
    //   :earlier 1f   bc|def|ghi   1,2  (the first write's state)
    //   :earlier 1f   abc|def|ghi  0,0
    //   :later 1f     bc|def|ghi   0,0
    //   :later 1f     bc|ef|ghi    1,0  (the second, on the branch left)
    //   :later 1f     bc|de|ghi    1,1  (past the newest write: the newest)
    //   :earlier 1f   bc|def|ghi   1,2
    let mut vim = HeadlessVim::new(TEXT, (0, 0));
    for keys in ["x", "jx"] {
        vim.feed(keys).unwrap();
        vim.model_mut().buffer_mut().did_save();
    }
    vim.feed("u$x").unwrap();
    assert_eq!(vim.text(), "bc\nde\nghi");
    walks(
        &mut vim,
        &[
            (":earlier 1f<CR>", "bc\ndef\nghi", (1, 2)),
            (":earlier 1f<CR>", TEXT, (0, 0)),
            (":later 1f<CR>", "bc\ndef\nghi", (0, 0)),
            (":later 1f<CR>", "bc\nef\nghi", (1, 0)),
            (":later 1f<CR>", "bc\nde\nghi", (1, 1)),
            (":earlier 1f<CR>", "bc\ndef\nghi", (1, 2)),
        ],
    );
}

/// `g-`, `:undo {N}` and `:earlier` walk only the typing origin's changes:
/// another origin's edit stays where the walk goes, and a walk that would
/// have to undo text that edit changed fails whole, as `u` does, changing
/// nothing even where its first steps could be taken, and stops a `|`
/// chain.
#[test]
fn another_origins_edit_is_kept() {
    let ai = Origin::Ai {
        agent: "agent".into(),
        session: "session".into(),
    };
    // Change 1 (`x`) undone, then 2 (`jiXY<Esc>`) and 3 (`jx`) on another
    // branch.
    let tree = || {
        let mut vim = HeadlessVim::new(TEXT, (0, 0));
        vim.feed("xujiXY<Esc>jx").unwrap();
        assert_eq!(vim.text(), "abc\nXYdef\ngi");
        vim
    };

    // An edit apart from every change: each walk keeps it.
    let apart = || {
        let mut vim = tree();
        let end = vim.text().len();
        vim.model_mut()
            .buffer_mut()
            .edit([(end..end, "\nAI")], ai.clone())
            .unwrap();
        vim
    };
    let mut vim = apart();
    walks(
        &mut vim,
        &[
            ("g-", "abc\nXYdef\nghi\nAI", (2, 1)),
            ("g-", "bc\ndef\nghi\nAI", (0, 0)),
            (":undo 3<CR>", "abc\nXYdef\ngi\nAI", (2, 1)),
            (":earlier 3<CR>", "abc\ndef\nghi\nAI", (1, 0)),
            ("g+", "bc\ndef\nghi\nAI", (0, 0)),
        ],
    );

    // An edit over change 2's text ("Yd" of "XYdef"): any walk that undoes
    // change 2 fails before undoing change 3.
    let over = || {
        let mut vim = tree();
        vim.model_mut()
            .buffer_mut()
            .edit([(5..7, "ZZ")], ai.clone())
            .unwrap();
        assert_eq!(vim.text(), "abc\nXZZef\ngi");
        vim
    };
    for keys in [
        "2g-",
        "3g-",
        ":undo 1<CR>",
        ":undo 0<CR>",
        ":earlier 2<CR>",
        ":earlier 1m<CR>",
    ] {
        let mut vim = over();
        let cursor = vim.cursor();
        let fed = vim.feed(keys);
        assert!(fed.is_err() || vim.state().failed(), "{keys}");
        assert_eq!(
            (vim.text(), vim.cursor()),
            ("abc\nXZZef\ngi".to_string(), cursor),
            "{keys}"
        );
        // And the history is where it was: one step back is change 3.
        vim.feed("g-").unwrap();
        assert_eq!(vim.text(), "abc\nXZZef\nghi", "{keys} then g-");
    }
    // A command piped after the failure doesn't run.
    let mut vim = over();
    let fed = vim.feed(":undo 1|s/a/Q/<CR>");
    assert!(fed.is_err() || vim.state().failed());
    assert_eq!(vim.text(), "abc\nXZZef\ngi");
}

/// In "...", a transaction `t` started, then set aside while change `n`
/// appends "n" (and, with `ai_too`, the AI appends "a" after it), then `t`
/// puts "t" first: `n` is change 1 and `t` change 2, made from its state,
/// though plain undo takes back `n` first. A walk takes back and makes
/// again the very changes its path names. No nvim probe: nvim can't set a
/// change aside.
#[test]
fn a_walk_steps_the_changes_its_path_names() {
    let ai = Origin::Ai {
        agent: "agent".into(),
        session: "session".into(),
    };
    let set_aside = |ai_too: bool| {
        let mut vim = HeadlessVim::new("...", (0, 0));
        {
            let buffer = &mut *vim.model_mut().buffer_mut();
            buffer.start_transaction(Origin::User);
            buffer.with_transaction_aside(|buffer| {
                buffer.edit([(3..3, "n")], Origin::User).unwrap();
                if ai_too {
                    buffer.edit([(4..4, "a")], ai.clone()).unwrap();
                }
            });
            buffer.edit([(0..0, "t")], Origin::User).unwrap();
            buffer.end_transaction().unwrap();
        }
        vim
    };
    for ai_too in [false, true] {
        let a = if ai_too { "a" } else { "" };
        for keys in ["g-", ":undo 1<CR>", ":earlier 1<CR>"] {
            let mut vim = set_aside(ai_too);
            vim.feed(keys).unwrap();
            assert!(!vim.state().failed(), "{keys}");
            assert_eq!(vim.text(), format!("...n{a}"), "{keys}");
            // And forward again: `t` made again, `n` kept.
            vim.feed("g+").unwrap();
            assert_eq!(vim.text(), format!("t...n{a}"), "{keys} g+");
            vim.feed(":undo 0<CR>").unwrap();
            assert_eq!(vim.text(), format!("...{a}"), "{keys} :undo 0");
            vim.feed(":undo 2<CR>").unwrap();
            assert_eq!(vim.text(), format!("t...n{a}"), "{keys} :undo 2");
        }
    }
    // The AI overwrote `t`'s "t": a walk back through it fails whole.
    for keys in ["g-", "2g-", ":undo 0<CR>", ":earlier 1<CR>"] {
        let mut vim = set_aside(false);
        vim.model_mut()
            .buffer_mut()
            .edit([(0..1, "T")], ai.clone())
            .unwrap();
        let fed = vim.feed(keys);
        assert!(fed.is_err() || vim.state().failed(), "{keys}");
        assert_eq!(vim.text(), "T...n", "{keys}");
    }
}

/// The write `:earlier {N}f` counts from is the one fe-vim's own steps
/// left, through new changes, but an undo or redo taken outside vim (the
/// editor's Undo) counts from the newest write again.
#[test]
fn a_step_outside_vim_counts_from_the_newest_write() {
    // nvim: x :w jx :w u <C-r>, then :earlier 1f → bc|def|ghi (the first
    // write's state).
    let saved_twice = || {
        let mut vim = HeadlessVim::new(TEXT, (0, 0));
        for keys in ["x", "jx"] {
            vim.feed(keys).unwrap();
            vim.model_mut().buffer_mut().did_save();
        }
        vim
    };
    let mut vim = saved_twice();
    vim.feed("u").unwrap();
    vim.model_mut().redo().unwrap();
    assert_eq!(vim.text(), "bc\nef\nghi");
    walks(&mut vim, &[(":earlier 1f<CR>", "bc\ndef\nghi", (1, 0))]);

    // Vim's own `u` of the second write's change counts from the write
    // before it (nvim: x :w jx :w u :earlier 1f → abc|def|ghi); the
    // editor's Undo leaves no such count, so back one is from the newest,
    // the first write's state.
    let mut vim = saved_twice();
    vim.feed("u").unwrap();
    vim.feed(":earlier 1f<CR>").unwrap();
    assert_eq!(vim.text(), TEXT);
    let mut vim = saved_twice();
    vim.model_mut().undo().unwrap();
    vim.feed(":earlier 1f<CR>").unwrap();
    assert_eq!(vim.text(), "bc\ndef\nghi");

    // A change made since keeps the write vim's undo left: nvim's x :w jx
    // :w u $x :earlier 1f goes to the first write's state.
    let mut vim = saved_twice();
    vim.feed("u$x").unwrap();
    walks(&mut vim, &[(":earlier 1f<CR>", "bc\ndef\nghi", (1, 2))]);
}

/// Undo takes change 1 back from under the set-aside change 2, and change
/// 3 is made from the root with 2 still applied: 3's state holds 2 too
/// (fe-buffer's `UndoNode::with`). Walks to each state undo and redo the
/// very nodes the tree's path names, in both directions, and one that
/// would undo text another origin has since changed fails before its first
/// step, though that step alone could be taken.
#[test]
fn a_walk_reaches_states_held_with_a_later_change() {
    let held = || {
        let mut vim = HeadlessVim::new("...", (0, 0));
        {
            let buffer = &mut *vim.model_mut().buffer_mut();
            buffer.start_transaction(Origin::User);
            buffer.with_transaction_aside(|buffer| {
                buffer.edit([(3..3, "n")], Origin::User).unwrap();
            });
            buffer.edit([(0..0, "t")], Origin::User).unwrap();
            buffer.end_transaction().unwrap();
            buffer.undo(|origin| *origin == Origin::User).unwrap();
            buffer.edit([(2..2, "x")], Origin::User).unwrap();
        }
        assert_eq!(vim.text(), "t.x..");
        vim
    };
    let mut vim = held();
    for (keys, text) in [
        (":undo 1<CR>", "...n"),
        (":undo 2<CR>", "t...n"),
        (":undo 0<CR>", "..."),
        (":undo 3<CR>", "t.x.."),
        (":undo 2<CR>", "t...n"),
        (":undo 3<CR>", "t.x.."),
        ("g-", "t...n"),
        ("g-", "...n"),
        ("g+", "t...n"),
        ("g+", "t.x.."),
        (":earlier 2<CR>", "...n"),
        (":later 2<CR>", "t.x.."),
    ] {
        vim.feed(keys).unwrap();
        assert!(!vim.state().failed(), "{keys}");
        assert_eq!(vim.text(), text, "{keys}");
    }

    // The AI overwrites t's "t": from change 3, a walk to change 1 would
    // undo x (which it could) and then t (which it can't), so it fails
    // whole; one to change 2 needs t kept and goes.
    let ai = Origin::Ai {
        agent: "agent".into(),
        session: "session".into(),
    };
    for keys in [":undo 1<CR>", "2g-", ":earlier 2<CR>", ":undo 0<CR>"] {
        let mut vim = held();
        vim.model_mut()
            .buffer_mut()
            .edit([(0..1, "T")], ai.clone())
            .unwrap();
        let fed = vim.feed(keys);
        assert!(fed.is_err() || vim.state().failed(), "{keys}");
        assert_eq!(vim.text(), "T.x..", "{keys}");
        vim.feed("g-").unwrap();
        assert_eq!(vim.text(), "T...n", "{keys} then g-");
    }
}

/// An undo and redo outside vim that come back to the state vim left
/// still forget the write vim's own step counted from.
#[test]
fn a_round_trip_outside_vim_counts_from_the_newest_write() {
    let mut vim = HeadlessVim::new(TEXT, (0, 0));
    for keys in ["x", "jx"] {
        vim.feed(keys).unwrap();
        vim.model_mut().buffer_mut().did_save();
    }
    // Vim's `u` of the second write's change counts from the first write
    // (nvim: x :w jx :w u :earlier 1f → abc|def|ghi, as
    // a_step_outside_vim_counts_from_the_newest_write checks).
    vim.feed("u").unwrap();
    vim.model_mut().redo().unwrap();
    vim.model_mut().undo().unwrap();
    assert_eq!(vim.text(), "bc\ndef\nghi");
    // Counted from the newest write instead, back one is the first write's
    // state, where it is.
    vim.feed(":earlier 1f<CR>").unwrap();
    assert!(!vim.state().failed());
    assert_eq!(vim.text(), "bc\ndef\nghi");
}

/// What vim keeps for steps by time and by write is each origin's own: a
/// step by the AI, even one with nothing to walk, leaves the user's be.
#[test]
fn each_origin_keeps_its_own_place() {
    let ai = Actor::Ai {
        agent: "agent".into(),
        session: "session".into(),
    };
    let as_ai = |vim: &mut HeadlessVim, line: &str| {
        vim.feed(":").unwrap();
        let submit = Invocation::of("vim.command_line_submit")
            .unwrap()
            .args(serde_json::json!({ "text": line }))
            .actor(ai.clone())
            .source(Source::Keyboard)
            .context(fe_vim::context(vim.state()));
        vim.dispatch(&submit).unwrap();
        assert!(!vim.state().failed(), "{line}");
    };

    // The user's changes 100 s and 200 s in; the AI's tree is empty.
    let now = Arc::new(AtomicU64::new(START));
    let mut vim = HeadlessVim::new(TEXT, (0, 0));
    let clock = now.clone();
    vim.model_mut()
        .buffer_mut()
        .set_clock(move || clock.load(Ordering::Relaxed));
    for (at, keys) in [(100, "x"), (200, "jx")] {
        now.store(START + at * 1000, Ordering::Relaxed);
        vim.feed(keys).unwrap();
    }
    as_ai(&mut vim, "earlier 10s");
    assert_eq!(vim.text(), "bc\nef\nghi");
    // From 201 s in, back to 191 s is nearest the change made at 200 s:
    // before it, by the rule earlier_by_time_reaches_an_abandoned_branch's
    // probe pins.
    walks(&mut vim, &[(":earlier 10s<CR>", "bc\ndef\nghi", (1, 0))]);

    // By write: the user's `u` counts from the first write, whatever the
    // AI's step with nothing to walk keeps for itself (nvim:
    // x :w jx :w u :earlier 1f → abc|def|ghi).
    let mut vim = HeadlessVim::new(TEXT, (0, 0));
    for keys in ["x", "jx"] {
        vim.feed(keys).unwrap();
        vim.model_mut().buffer_mut().did_save();
    }
    vim.feed("u").unwrap();
    as_ai(&mut vim, "earlier 1f");
    vim.feed(":earlier 1f<CR>").unwrap();
    assert_eq!(vim.text(), TEXT);
}
