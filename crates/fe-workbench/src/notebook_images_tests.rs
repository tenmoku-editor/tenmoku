//! Images under notebook cells (`notebook_images.rs`), through the real
//! kernel script and a headless workbench. Unix only, as `notebook_tests`,
//! whose fixture they use: they need `python3` on the `PATH`.
#![cfg(unix)]

use fe_gpui::{EditorView, HostBlockKind};
use gpui::{Entity, TestAppContext, VisualTestContext};

use crate::{
    notebook, notebook_images,
    notebook_tests::{Fixture, dispatch, gated, open, output_lines},
    tests::until,
};

/// Cell source that defines `png(w, h)`, a valid solid PNG, and
/// `header(w, h)`, one that is only a signature and an IHDR.
const HELPERS: &str = "# %%
import zlib, struct
def chunk(t, d):
    return struct.pack('>I', len(d)) + t + d + struct.pack('>I', zlib.crc32(t + d) & 0xffffffff)
def png(w, h):
    raw = b''.join(b'\\x00' + bytes((200, 30, 30)) * w for _ in range(h))
    ihdr = struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0)
    return b'\\x89PNG\\r\\n\\x1a\\n' + chunk(b'IHDR', ihdr) + chunk(b'IDAT', zlib.compress(raw)) + chunk(b'IEND', b'')
def header(w, h):
    ihdr = struct.pack('>IIBBBBB', w, h, 8, 2, 0, 0, 0)
    return b'\\x89PNG\\r\\n\\x1a\\n' + struct.pack('>I', 13) + b'IHDR' + ihdr + b'\\0\\0\\0\\0'
";

const FAILED: &str = "Image could not be shown";

/// What a notebook block of the editor is, in order.
#[derive(Debug, PartialEq)]
enum Block {
    Text(Vec<String>),
    Image(u32),
}

fn blocks(editor: &Entity<EditorView>, cx: &mut VisualTestContext) -> Vec<Block> {
    editor.read_with(cx, |editor, _| {
        (editor.blocks().iter())
            .filter(|block| notebook::is_ours(block.id))
            .map(|block| match &block.kind {
                HostBlockKind::Lines { lines, .. } => {
                    Block::Text(lines.iter().map(ToString::to_string).collect())
                }
                _ => Block::Image(block.rows),
            })
            .collect()
    })
}

fn images(blocks: &[Block]) -> Vec<u32> {
    (blocks.iter())
        .filter_map(|block| match block {
            Block::Image(rows) => Some(*rows),
            Block::Text(_) => None,
        })
        .collect()
}

fn text(lines: &[&str]) -> Block {
    Block::Text(lines.iter().map(ToString::to_string).collect())
}

/// A fixture on `HELPERS` and `cells`, all of them run.
fn run_all<'a>(cx: &'a mut TestAppContext, cells: &str) -> Fixture<'a> {
    let mut f = open(cx, "images.py", &format!("{HELPERS}\n{cells}"), true);
    gated(&mut f);
    dispatch("notebook.run_all", None, f.cx);
    f
}

/// A fake interpreter for the kernel: it answers the protocol from a script
/// of events, not by running Python. `.venv/bin/python` in the root is what
/// the workbench picks for the project, and this one reads `events.jsonl`
/// beside it: for each cell it is sent, `busy`, then each line of the file
/// with `@ID@` the cell's id, then `done`.
const FAKE_KERNEL: &str = r#"#!/bin/sh
dir=$(dirname "$0")
echo '{"kind":"ready","python":"3.12.0"}'
while IFS= read -r line; do
  case "$line" in
    *'"op":"exec"'*) ;;
    *) continue ;;
  esac
  id=$(printf '%s' "$line" | sed 's/.*"id": *\([0-9][0-9]*\).*/\1/')
  echo "{\"id\":$id,\"kind\":\"busy\"}"
  sed "s/@ID@/$id/" "$dir/events.jsonl"
  echo "{\"id\":$id,\"kind\":\"done\",\"ok\":true}"
done
"#;

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for byte in data {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (!(crc & 1)).wrapping_add(1));
        }
    }
    !crc
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend(kind);
    out.extend(data);
    out.extend(crc32(&[kind.as_slice(), data].concat()).to_be_bytes());
    out
}

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// A valid solid-colour PNG of `width` by `height`, its pixels in stored
/// (uncompressed) deflate blocks.
fn png(width: u32, height: u32) -> Vec<u8> {
    let row = [&[0u8][..], &[200, 30, 30].repeat(width as usize)].concat();
    let raw = row.repeat(height as usize);
    let (mut a, mut b) = (1u32, 0u32);
    for byte in &raw {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65535).collect();
    for (ix, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(ix + 1 == blocks.len()));
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(*block);
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut ihdr = [width.to_be_bytes(), height.to_be_bytes()].concat();
    ihdr.extend([8, 2, 0, 0, 0]);
    [
        SIGNATURE.to_vec(),
        chunk(b"IHDR", &ihdr),
        chunk(b"IDAT", &zlib),
        chunk(b"IEND", &[]),
    ]
    .concat()
}

/// A signature and an IHDR saying `width` by `height`, and nothing after.
fn header(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = SIGNATURE.to_vec();
    bytes.extend(13u32.to_be_bytes());
    bytes.extend(b"IHDR");
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 2, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

/// A kernel message of the fake stream.
fn say_text(text: &str) -> String {
    format!(r#"{{"id":@ID@,"kind":"stream","name":"stdout","text":"{text}"}}"#)
}

fn say_image(bytes: &[u8]) -> String {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let b64 = STANDARD.encode(bytes);
    format!(r#"{{"id":@ID@,"kind":"image","mime":"image/png","b64":"{b64}"}}"#)
}

/// A fixture whose one cell is run through the fake kernel, which says
/// `events` for it.
fn run_fake<'a>(cx: &'a mut TestAppContext, events: &[String]) -> Fixture<'a> {
    use std::os::unix::fs::PermissionsExt as _;
    let mut f = open(cx, "images.py", "# %%\nrun_me()\n", true);
    let bin = f.path.parent().unwrap().join(".venv/bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("events.jsonl"), events.join("\n") + "\n").unwrap();
    let python = bin.join("python");
    std::fs::write(&python, FAKE_KERNEL).unwrap();
    std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).unwrap();
    gated(&mut f);
    dispatch("notebook.run_all", None, f.cx);
    f
}

#[gpui::test]
fn png_event_makes_a_reserve_block_and_draws_over_it(cx: &mut TestAppContext) {
    let events = [
        say_text("before\\n"),
        say_image(&png(100, 60)),
        say_text("after\\n"),
        say_image(&png(50, 2000)),
    ];
    let f = run_fake(cx, &events);
    let (editor, cx) = (f.editor.clone(), f.cx);
    // The text before and after the image keep their order around it.
    until(cx, "before, an image, after, a tall image", |cx| {
        let shown = blocks(&editor, cx);
        shown.len() == 4 && shown[2] == text(&["after"])
    });
    let shown = blocks(&editor, cx);
    assert_eq!(shown[0], text(&["before"]));
    assert!(matches!(shown[1], Block::Image(_)), "{shown:?}");
    assert!(matches!(shown[3], Block::Image(_)), "{shown:?}");

    // The first frame guesses the line height: a later one measures it, and
    // the rows follow. The width is the text area's, the gutter left out.
    let reserved = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| editor.reserved_blocks().to_vec())
    };
    let text_left = |cx: &mut VisualTestContext| {
        editor.read_with(cx, |editor, _| editor.drawn_gutter().map(|g| g.text_left))
    };
    until(cx, "rows measured from the frame", |cx| {
        let shown = images(&blocks(&editor, cx));
        let reserved = reserved(cx);
        let (Some(left), [small, tall]) = (text_left(cx), &reserved[..]) else {
            return false;
        };
        let line = f32::from(small.bounds.size.height) / shown[0] as f32;
        let width = f32::from(small.bounds.right() - left);
        let expect = (60. * (width / 100.).min(1.) / line).ceil() as u32;
        shown == [expect.clamp(1, 24), 24]
            && f32::from(tall.bounds.size.height) / 24. - line < 0.01
            && notebook_images::drawn().len() == 2
    });

    // Drawn over its block in the text area, inside the clip, its aspect
    // ratio kept; the tall one scaled down to its 24 rows.
    let (reserved, drawn) = (reserved(cx), notebook_images::drawn());
    let left = text_left(cx).unwrap();
    assert!(left > reserved[0].bounds.left(), "the gutter has a width");
    for (ix, (block, (id, at, clip))) in reserved.iter().zip(&drawn).enumerate() {
        assert_eq!(*id, block.id);
        assert_eq!(at.origin.x, left, "starts where the code does");
        assert_eq!(at.origin.y, block.bounds.origin.y);
        assert!(at.right() <= block.bounds.right());
        assert!(at.size.height <= block.bounds.size.height);
        assert!(clip.left() >= left, "the clip leaves the gutter out");
        // The first is whole in the window; the tall one runs past its bottom,
        // where the clip cuts it.
        assert!(clip.contains(&at.origin));
        if ix == 0 {
            assert_eq!(clip.intersect(at), *at, "drawn inside the clip");
        }
        let aspect = f32::from(at.size.width) / f32::from(at.size.height);
        let want = [100. / 60., 50. / 2000.][ix];
        assert!((aspect - want).abs() < 0.01, "{aspect} vs {want}");
    }
    assert!(drawn[1].1.size.height < gpui::px(2000.));
    assert_eq!(notebook_images::live(), 2);
}

#[gpui::test]
fn oversized_and_broken_images_are_refused(cx: &mut TestAppContext) {
    // One cell's stream: an image over 8192 on a side, a corrupt one, one over
    // 8 MiB, then 20 small ones: the run's 21st image on is past its cap, so the host
    // keeps the first 17 small ones.
    let mut events = vec![
        say_image(&header(8193, 8192)),
        say_image(&[header(10, 10), b"garbage".to_vec()].concat()),
        say_image(&[header(10, 10), vec![0; 9 * 1024 * 1024]].concat()),
    ];
    events.extend((0..20).map(|_| say_image(&png(8, 8))));
    events.push(say_text("after the big ones\\n"));
    let f = run_fake(cx, &events);
    let (editor, cx) = (f.editor.clone(), f.cx);
    until(cx, "the cell's output", |cx| {
        output_lines(&editor, cx)
            .iter()
            .any(|line| line == "after the big ones")
    });
    until(cx, "the decoding to end", |cx| {
        let shown = blocks(&editor, cx);
        shown
            .iter()
            .filter(|block| **block == text(&[FAILED]))
            .count()
            == 2
    });
    let shown = blocks(&editor, cx);
    // The oversized one and the corrupt one are text, in the order sent.
    assert_eq!(shown[0], text(&[FAILED]), "{shown:?}");
    assert_eq!(shown[1], text(&[FAILED]), "{shown:?}");
    // The 9 MiB one and the 21st on are notes: 17 of the 23 are images.
    assert_eq!(images(&shown).len(), 17, "{shown:?}");
    let lines = output_lines(&editor, cx);
    let said = |what: &str| lines.iter().filter(|line| line.contains(what)).count();
    assert_eq!(said("more than 20 images"), 1, "{lines:?}");
    assert_eq!(said("over 8 MiB"), 1, "{lines:?}");
    // Only the ones whose headers passed were decoded.
    until(cx, "17 pictures", |_| notebook_images::live() == 17);
}

#[test]
fn the_host_keeps_20_images_and_8_mib_of_each() {
    let tiny = || notebook_images_png();
    let mut sends: Vec<Vec<u8>> = (0..22).map(|_| tiny()).collect();
    sends.insert(0, vec![0; 8 * 1024 * 1024 + 1]);
    let (kept, lines) = crate::notebook::image_output(sends);
    // The one that was too big counts among the 20 the run may send, as the
    // kernel counts it.
    assert_eq!(kept, 19);
    assert_eq!(
        lines,
        [
            "Image dropped: over 8 MiB",
            "Image dropped: more than 20 images in one run"
        ]
    );
}

/// A PNG signature and an IHDR of 4 by 4: all the host reads before
/// decoding.
fn notebook_images_png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(13u32.to_be_bytes());
    bytes.extend(b"IHDR");
    bytes.extend(4u32.to_be_bytes());
    bytes.extend(4u32.to_be_bytes());
    bytes.extend([8, 2, 0, 0, 0, 0, 0, 0, 0]);
    bytes
}

#[test]
fn the_header_decides_what_is_decoded() {
    let size = |w: u32, h: u32| {
        let mut bytes = notebook_images_png();
        bytes[16..20].copy_from_slice(&w.to_be_bytes());
        bytes[20..24].copy_from_slice(&h.to_be_bytes());
        notebook_images::png_size(&bytes)
    };
    assert_eq!(size(3, 5), Some((3, 5)));
    assert_eq!(size(0, 5), None);
    assert_eq!(notebook_images::png_size(b"GIF89a"), None);
    assert_eq!(notebook_images::png_size(&[]), None);
}

#[gpui::test]
fn clear_outputs_drops_decoded_images(cx: &mut TestAppContext) {
    // Checked before the run: a fast kernel can finish the cell, and decode
    // both pictures, inside `run_all`'s draw.
    assert_eq!(notebook_images::live(), 0);
    let f = run_all(cx, "# %%\ndisplay(png(30, 30))\ndisplay(png(30, 30))\n");
    let (editor, cx) = (f.editor.clone(), f.cx);
    let window = cx.update(|window, _| window.window_handle().window_id());
    // Each picture is dropped from the window's atlas, the one the command
    // ran in too: how many have been, in this window.
    let atlas = |_: &mut VisualTestContext| {
        (notebook_images::released().iter())
            .filter(|(_, id)| *id == window)
            .count()
    };
    until(cx, "two pictures", |_| notebook_images::live() == 2);
    let before = atlas(cx);
    dispatch("notebook.clear_outputs", None, cx);
    assert_eq!(notebook_images::live(), 0);
    assert_eq!(notebook_images::retired(), 0, "no pixels held back");
    until(cx, "both dropped from the window's atlas", |cx| {
        atlas(cx) == before + 2
    });
    assert_eq!(blocks(&editor, cx), []);

    // A restart lets the pixels go too: the blocks say so, as text.
    dispatch("notebook.run_all", None, cx);
    until(cx, "two pictures again", |_| notebook_images::live() == 2);
    let before = atlas(cx);
    dispatch("notebook.restart_kernel", None, cx);
    assert_eq!(notebook_images::live(), 0);
    assert_eq!(notebook_images::retired(), 0, "no pixels held back");
    until(cx, "both dropped from the window's atlas", |cx| {
        atlas(cx) == before + 2
    });
    let shown = blocks(&editor, cx);
    assert_eq!(shown.len(), 2, "{shown:?}");
    assert!(images(&shown).is_empty());
    assert!(matches!(&shown[0], Block::Text(lines) if lines[0].contains("restart")));
}

#[gpui::test]
fn closing_the_editor_drops_decoded_images(cx: &mut TestAppContext) {
    let f = run_all(cx, "# %%\ndisplay(png(30, 30))\n");
    let (workbench, cx) = (f.workbench.clone(), f.cx);
    until(cx, "a picture", |_| notebook_images::live() == 1);
    let pane = workbench.read_with(cx, |workbench, _| workbench.pane().clone());
    cx.update(|window, cx| pane.update(cx, |pane, cx| pane.close_active(window, cx)));
    let window = cx.update(|window, _| window.window_handle().window_id());
    until(cx, "the picture let go", |_| {
        notebook_images::live() == 0
            && notebook_images::retired() == 0
            && (notebook_images::released().iter()).any(|(_, id)| *id == window)
    });
}

#[gpui::test]
fn display_png_bytes_through_the_real_kernel(cx: &mut TestAppContext) {
    let cells = "# %%\nclass Plot:\n    def _repr_png_(self):\n        return png(30, 30)\n\n\
display(Plot())\ndisplay(png(30, 30))\ndisplay(5)\ndisplay('text')\ndisplay(b'abc')\n";
    let f = run_all(cx, cells);
    let (editor, cx) = (f.editor.clone(), f.cx);
    until(cx, "the three results", |cx| {
        output_lines(&editor, cx).len() == 3
    });
    // The two PNGs are images; the rest comes back as a result's repr.
    assert_eq!(
        output_lines(&editor, cx),
        ["Out: 5", "Out: 'text'", "Out: b'abc'"]
    );
    let shown = blocks(&editor, cx);
    assert_eq!(images(&shown).len(), 2, "{shown:?}");
    assert_eq!(shown.len(), 3, "{shown:?}");
}

/// Whether the interpreter the kernel will use (`python3` on the `PATH`)
/// can import matplotlib.
fn has_matplotlib() -> bool {
    (std::process::Command::new("python3").args(["-c", "import matplotlib"]))
        .output()
        .is_ok_and(|output| output.status.success())
}

#[gpui::test]
fn matplotlib_figures_become_images_when_installed(cx: &mut TestAppContext) {
    if !has_matplotlib() {
        eprintln!(
            "matplotlib_figures_become_images_when_installed: \
             python3 can't import matplotlib, so this test is skipped"
        );
        return;
    }
    eprintln!("matplotlib_figures_become_images_when_installed: matplotlib found, running");
    let cells = "# %%\nimport matplotlib.pyplot as plt\n_ = plt.plot([1, 2, 3])\n\n\
# %%\nprint('open figures:', len(plt.get_fignums()))\n\n\
# %%\n_ = plt.plot([3, 2, 1])\nplt.show()\nprint('after show:', len(plt.get_fignums()))\n";
    let f = run_all(cx, cells);
    let (editor, cx) = (f.editor.clone(), f.cx);
    until(cx, "the third cell's output", |cx| {
        output_lines(&editor, cx).contains(&"after show: 0".to_owned())
    });
    // One PNG at the end of the first cell, whose figure was closed; one
    // from `plt.show()`, ahead of the line printed after it.
    let lines = output_lines(&editor, cx);
    assert_eq!(lines, ["open figures: 0", "after show: 0"]);
    let shown = blocks(&editor, cx);
    assert_eq!(images(&shown).len(), 2, "{shown:?}");
    until(cx, "two pictures", |_| notebook_images::live() == 2);
}

/// `plt.show()` sends the figures at once however pyplot got imported:
/// here through `importlib`, and loaded again by `reload`, with a stand-in `matplotlib` package so the
/// test needs no matplotlib.
#[gpui::test]
fn show_sends_figures_when_pyplot_comes_in_by_importlib(cx: &mut TestAppContext) {
    let mut f = open(
        cx,
        "images.py",
        "# %%\nimport importlib\nplt = importlib.import_module('matplotlib.pyplot')\nimportlib.reload(plt)\n\
plt.show()\nprint('after show')\n",
        true,
    );
    let package = f.path.parent().unwrap().join("matplotlib");
    std::fs::create_dir_all(&package).unwrap();
    std::fs::write(package.join("__init__.py"), "").unwrap();
    let hex: String = png(8, 8).iter().map(|byte| format!("{byte:02x}")).collect();
    std::fs::write(
        package.join("pyplot.py"),
        format!(
            "import io\nopen_figures = [1]\n\
def show():\n    raise RuntimeError('the real show')\n\
def get_fignums():\n    return list(open_figures)\n\
class Figure:\n    def savefig(self, out, **kwargs):\n        out.write(bytes.fromhex('{hex}'))\n\
def figure(number):\n    return Figure()\n\
def close(number):\n    open_figures.remove(number)\n"
        ),
    )
    .unwrap();
    gated(&mut f);
    dispatch("notebook.run_all", None, f.cx);
    let (editor, cx) = (f.editor.clone(), f.cx);
    until(cx, "the output", |cx| {
        blocks(&editor, cx).len() == 2 && notebook_images::live() == 1
    });
    // The figure came out of `plt.show()`, ahead of what was printed after
    // it, not at the cell's end.
    let shown = blocks(&editor, cx);
    assert!(matches!(shown[0], Block::Image(_)), "{shown:?}");
    assert_eq!(shown[1], text(&["after show"]));
}

#[gpui::test]
fn the_kernel_never_imports_matplotlib_itself(cx: &mut TestAppContext) {
    let cells = "# %%\nimport sys\nprint('matplotlib' in sys.modules, 'matplotlib.pyplot' in sys.modules)\n";
    let f = run_all(cx, cells);
    let (editor, cx) = (f.editor.clone(), f.cx);
    until(cx, "the output", |cx| !output_lines(&editor, cx).is_empty());
    assert_eq!(output_lines(&editor, cx), ["False False"]);
    assert!(
        blocks(&editor, cx)
            .iter()
            .all(|block| matches!(block, Block::Text(_)))
    );
}
