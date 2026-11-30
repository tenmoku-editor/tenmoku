//! A launch that fails at once hands its document back before a host may
//! have read where the document went; the route still has to say (T2222).

use std::sync::Arc;

use fe_buffer::Buffer;

use super::manager;
use crate::{LocalLauncher, ServerSpec, ServerStatus};

#[test]
fn a_failed_launch_keeps_the_route_to_its_instance() {
    let root = tempfile::tempdir().unwrap();
    // A command that isn't there: the launch returns not found.
    let command = root.path().join("no-such-server");
    let (mut manager, events) = manager(Arc::new(LocalLauncher), None);
    manager.register_spec(ServerSpec {
        command,
        languages: vec!["text".into()],
        ..ServerSpec::new("missing", "")
    });
    let mut buffer = Buffer::new("text\n");
    let subscription = buffer.subscribe();
    let opened = manager
        .open(
            Some(root.path()),
            buffer.id(),
            buffer.text().clone(),
            buffer.version(),
            subscription,
            &root.path().join("a.txt"),
            "text",
        )
        .unwrap()
        .expect("an instance to launch it on");
    // `Stopped` is sent after the document is handed back.
    assert_eq!(events.status(opened), ServerStatus::Starting);
    let stopped = events.status(opened);
    assert!(matches!(stopped, ServerStatus::Stopped(Some(_))));

    let placed: Vec<_> = (manager.route_servers(buffer.id()).into_iter())
        .map(|server| (server.name, server.placed))
        .collect();
    assert_eq!(placed, [("missing".to_owned(), Some(opened))]);
}
