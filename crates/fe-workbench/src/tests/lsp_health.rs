//! A language server's health in the status item, with a toast when it
//! turns bad (T2110).

use std::time::Duration;

use gpui::{AppContext as _, TestAppContext};
use kiln_shell::StatusTone;
use lsp_types::{
    LSPAny, LSPObject, MessageType, ShowMessageParams,
    notification::{Notification, ShowMessage},
};

use crate::tests::lsp::Lsp;
use crate::workbench::toast::Level;
use crate::workbench::toast::notification_inbox::NotificationSource;

/// rust-analyzer's readiness notification, which carries its health:
/// declared here as tests/lsp.rs declares it for its own use.
enum ServerStatusNotification {}

impl Notification for ServerStatusNotification {
    type Params = LSPAny;
    const METHOD: &'static str = "experimental/serverStatus";
}

const SCRIPTS: &str = "Failed to run build scripts";
const METADATA: &str = "cargo metadata failed";
const WORKSPACE: &str = "Failed to load workspace";

/// Sends a quiescent `experimental/serverStatus` of `health`, saying
/// `message` about it if there is one.
fn report(s: &Lsp, health: &str, message: Option<&str>) {
    let mut status = LSPObject::new();
    status.insert("health".into(), health.into());
    status.insert("quiescent".into(), true.into());
    if let Some(message) = message {
        status.insert("message".into(), message.into());
    }
    s.fake
        .notify::<ServerStatusNotification>(LSPAny::Object(status));
}

/// The tone of the language server's status item, while it has one.
fn tone(s: &mut Lsp) -> Option<StatusTone> {
    let bar = s.workbench.read_with(&s.cx, |w, _| w.status_bar().clone());
    let items = s.cx.read_entity(&bar, |bar, cx| bar.items(cx));
    (items.iter())
        .find(|item| item.id == crate::lsp::ITEM)
        .map(|item| item.tone)
}

/// What each toast shown says: level, message, detail, the label of its
/// action button, and who raised it.
type Shown = (
    Level,
    String,
    Option<String>,
    Option<String>,
    Option<NotificationSource>,
);

fn toasts(s: &mut Lsp) -> Vec<Shown> {
    let toasts = s.workbench.read_with(&s.cx, |w, _| w.toasts().clone());
    toasts.read_with(&s.cx, |layer, _| {
        (layer.queue().shown().iter())
            .map(|entry| {
                let toast = &entry.toast;
                (
                    toast.level,
                    toast.message.clone(),
                    toast.detail.clone(),
                    (toast.action.as_ref()).map(|(label, _)| label.clone()),
                    toast.source,
                )
            })
            .collect()
    })
}

/// A ready server with nothing wrong: no item at all.
fn ready(cx: &mut TestAppContext) -> Lsp {
    let mut s = Lsp::new(cx);
    s.open("src/main.rs");
    s.fake.wait_initialized();
    report(&s, "ok", None);
    s.wait_item(None);
    s
}

#[gpui::test]
fn a_warning_health_shows_in_the_status_item_and_toasts_once(cx: &mut TestAppContext) {
    let mut s = ready(cx);

    report(&s, "warning", Some(SCRIPTS));
    s.wait_item(Some(&format!("rust-analyzer: {SCRIPTS}")));
    assert_eq!(tone(&mut s), Some(StatusTone::Warning));
    assert_eq!(
        toasts(&mut s),
        [(
            Level::Warning,
            "rust-analyzer".to_owned(),
            Some(SCRIPTS.to_owned()),
            Some("Show Log".to_owned()),
            Some(NotificationSource::Lsp),
        )]
    );

    // The same health again is the same trouble: the item stands and no
    // second toast is raised. fe-lsp doesn't even report this one.
    report(&s, "warning", Some(SCRIPTS));
    s.draw();
    s.wait_item(Some(&format!("rust-analyzer: {SCRIPTS}")));
    assert_eq!(
        toasts(&mut s).len(),
        1,
        "one toast for one turn for the worse"
    );

    // Something else wrong at the same level is reported, so it reaches
    // the host's own guard: the item follows it, the toast doesn't repeat.
    report(&s, "warning", Some(WORKSPACE));
    s.wait_item(Some(&format!("rust-analyzer: {WORKSPACE}")));
    assert_eq!(tone(&mut s), Some(StatusTone::Warning));
    assert_eq!(
        toasts(&mut s).len(),
        1,
        "another warning is not another turn for the worse"
    );
}

#[gpui::test]
fn a_warning_with_the_first_ready_status_is_not_cleared_by_it(cx: &mut TestAppContext) {
    let mut s = Lsp::new(cx);
    s.open("src/main.rs");
    s.fake.wait_initialized();

    // The status that first says the server is quiescent is the one
    // carrying the warning, so the health arrives and the `Ready` status
    // follows it. Ready must not clear what the same notification said.
    report(&s, "warning", Some(SCRIPTS));
    s.wait_item(Some(&format!("rust-analyzer: {SCRIPTS}")));
    assert_eq!(tone(&mut s), Some(StatusTone::Warning));
    assert_eq!(toasts(&mut s).len(), 1, "the first warning toasts");
}

#[gpui::test]
fn ok_health_clears_the_item(cx: &mut TestAppContext) {
    let mut s = ready(cx);
    report(&s, "warning", Some(SCRIPTS));
    s.wait_item(Some(&format!("rust-analyzer: {SCRIPTS}")));

    // Well again: the item goes back to the status's, which a ready
    // server with nothing to say doesn't have.
    report(&s, "ok", None);
    s.wait_item(None);
    assert_eq!(tone(&mut s), None);
    assert_eq!(toasts(&mut s).len(), 1, "getting better raises no toast");
}

#[gpui::test]
fn an_error_health_shows_in_the_error_tone(cx: &mut TestAppContext) {
    let mut s = ready(cx);

    report(&s, "error", Some(METADATA));
    s.wait_item(Some(&format!("rust-analyzer: {METADATA}")));
    assert_eq!(tone(&mut s), Some(StatusTone::Error));
    assert_eq!(
        toasts(&mut s),
        [(
            Level::Error,
            "rust-analyzer".to_owned(),
            Some(METADATA.to_owned()),
            Some("Show Log".to_owned()),
            Some(NotificationSource::Lsp),
        )]
    );
}

#[gpui::test]
fn a_restart_clears_the_health(cx: &mut TestAppContext) {
    let mut s = ready(cx);
    report(&s, "warning", Some(SCRIPTS));
    s.wait_item(Some(&format!("rust-analyzer: {SCRIPTS}")));

    // The health was that session's: a restart shows the restart, not the
    // trouble the server that crashed was in.
    s.fake.crash_at(1);
    s.wait_item(Some("rust-analyzer: restarting (1/5)"));
    s.clock.wait_for_sleep(Duration::from_secs(1));
    s.clock.advance(Duration::from_secs(1));
    s.fake.wait_initialized_at(2);

    report(&s, "ok", None);
    s.wait_item(None);
    assert_eq!(tone(&mut s), None);
}

#[gpui::test]
fn a_server_message_shows_over_its_health(cx: &mut TestAppContext) {
    let mut s = ready(cx);
    report(&s, "warning", Some(SCRIPTS));
    s.wait_item(Some(&format!("rust-analyzer: {SCRIPTS}")));

    // What the server asked to be shown is newer than its health, and
    // shows in its place until it has something else to say.
    s.fake.notify::<ShowMessage>(ShowMessageParams {
        typ: MessageType::INFO,
        message: "Loaded 3 crates".into(),
    });
    s.wait_item(Some("Loaded 3 crates"));
    assert_eq!(tone(&mut s), Some(StatusTone::Default));
}
