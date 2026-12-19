//! What the cargo parser's tests share.

use std::time::Duration;

use fe_runlog::BuildTimeline;

pub(crate) fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A `compiler-artifact` line.
pub(crate) fn artifact(id: &str, fresh: bool) -> String {
    format!(r#"{{"reason":"compiler-artifact","package_id":"{id}","fresh":{fresh}}}"#)
}

/// The crate each of `timeline`'s messages is put on.
pub(crate) fn spans_of(timeline: &BuildTimeline) -> Vec<Option<usize>> {
    timeline.messages.iter().map(|m| m.span).collect()
}
