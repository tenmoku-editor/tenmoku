//! Times the append check and growing in place on a 400 MiB file. Run in
//! release:
//!
//! ```sh
//! cargo run --release -p fe-fileview --example append_check
//! ```
//!
//! It writes a 400 MiB file of log lines to `$TMPDIR`, so the page cache is
//! warm, and deletes it afterwards. The file is created by `tempfile`, never at
//! a guessable path. It then times, each as the median and the slowest of
//! many calls:
//!
//! - a `stat` of the path alone, `FileView::check`, and
//!   `FileView::check_growth` on an unchanged file;
//! - `check_growth` once an append has landed: the `stat`, two 4 KiB `pread`s
//!   and the compare;
//! - `grow` and `LineIndex::extend` (until `Complete`) after appends of 4 KiB
//!   and 1 MiB.

use std::fs::{self, OpenOptions};
use std::hint::black_box;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use fe_fileview::{FileView, Growth, IndexState, LineIndex};

const MIB: u64 = 1024 * 1024;
const LINE: &str = "2026-12-17T10:42:07.123Z INFO server: request done status=200 ms=12\n";

/// Writes `len` bytes of lines to a new temporary file, which is deleted when
/// it is dropped, however the example ends.
fn generate(len: u64) -> io::Result<tempfile::NamedTempFile> {
    let mut generated = tempfile::Builder::new()
        .prefix("fe-fileview-append-check-")
        .suffix(".log")
        .tempfile()?;
    let mut block = LINE.repeat(MIB as usize / LINE.len()).into_bytes();
    let file = generated.as_file_mut();
    let mut written = 0;
    while written < len {
        block.truncate(block.len().min((len - written) as usize));
        file.write_all(&block)?;
        written += block.len() as u64;
    }
    file.sync_all()?;
    Ok(generated)
}

/// The median and the slowest of `times`.
fn summary(mut times: Vec<Duration>) -> String {
    times.sort();
    let median = times[times.len() / 2];
    let max = times[times.len() - 1];
    format!(
        "median {:.2} µs, max {:.1} µs ({} runs)",
        median.as_secs_f64() * 1e6,
        max.as_secs_f64() * 1e6,
        times.len()
    )
}

/// Times `f` `runs` times, after as many unmeasured runs to warm up.
fn time(runs: usize, mut f: impl FnMut()) -> Vec<Duration> {
    for _ in 0..runs {
        f();
    }
    (0..runs)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed()
        })
        .collect()
}

fn append(path: &Path, bytes: &[u8]) -> io::Result<()> {
    OpenOptions::new().append(true).open(path)?.write_all(bytes)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let len = 400 * MIB;
    println!(
        "writing {} MiB to {}",
        len / MIB,
        std::env::temp_dir().display()
    );
    let generated = generate(len)?;
    let path = generated.path();

    let view = Arc::new(FileView::open(path)?);
    let index = LineIndex::build(Arc::clone(&view));
    let start = Instant::now();
    while index.progress().state == IndexState::Building {
        thread::sleep(Duration::from_micros(200));
    }
    println!(
        "index of {} MiB: {:?} in {:.0} ms",
        view.len() / MIB,
        index.progress().state,
        start.elapsed().as_secs_f64() * 1e3
    );

    let runs = 100_000;
    let stat = time(runs, || {
        black_box(fs::metadata(path).ok());
    });
    println!("stat alone:                    {}", summary(stat));
    let check = time(runs, || {
        black_box(view.check());
    });
    println!("check, unchanged:              {}", summary(check));
    let unchanged = time(runs, || {
        assert_eq!(view.check_growth(), Growth::Unchanged);
    });
    println!("check_growth, unchanged:       {}", summary(unchanged));

    // Until the view grows, every check finds the append and compares.
    append(path, LINE.as_bytes())?;
    let grew = time(runs, || {
        assert!(matches!(view.check_growth(), Growth::Grew { .. }));
    });
    println!("check_growth, after an append: {}", summary(grew));

    for (size, appends) in [(4 * 1024, 200), (MIB as usize, 50)] {
        let bytes = LINE.repeat(size.div_ceil(LINE.len())).into_bytes();
        let (mut grows, mut extends) = (Vec::new(), Vec::new());
        for _ in 0..appends {
            append(path, &bytes[..size])?;
            let Growth::Grew { len } = view.check_growth() else {
                return Err("not an append".into());
            };
            let start = Instant::now();
            view.grow(len)?;
            grows.push(start.elapsed());
            let start = Instant::now();
            index.extend();
            while index.progress().state == IndexState::Building {
                thread::yield_now();
            }
            extends.push(start.elapsed());
            assert_eq!(index.progress().state, IndexState::Complete);
        }
        let grow = format!("grow after {} KiB:", size / 1024);
        let extend = format!("extend after {} KiB:", size / 1024);
        println!("{grow:<31}{}", summary(grows));
        println!("{extend:<31}{}", summary(extends));
    }
    Ok(())
}
