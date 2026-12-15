//! The web pages the Help menu opens: nothing is fetched, the browser is
//! handed the URL.

use kiln_l10n::verbatim;

use crate::crash_notice::encode;

/// The user documentation.
const DOCS: &str = "https://tenmoku.dev/docs";

/// The repository's issue templates.
const ISSUE_CHOOSER: &str = "https://github.com/tenmoku-editor/tenmoku/issues/new/choose";

/// The documentation's URL.
pub(crate) fn documentation() -> &'static str {
    DOCS
}

/// The issue chooser's URL, with `version` and the OS in the `version` and
/// `os` fields `.github/ISSUE_TEMPLATE/bug_report.yml` has.
pub(crate) fn report_issue(version: &str) -> String {
    let os = format!(
        verbatim!("{} {}"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    format!(
        verbatim!("{}?version={}&os={}"),
        ISSUE_CHOOSER,
        encode(version),
        encode(&os)
    )
}
