// SPDX-License-Identifier: Apache-2.0

//! A guest's log message reaches the host's callback cut to 16 KiB, with a marker naming what
//! was dropped, whatever its size.

use std::sync::{Arc, Mutex};

use kiln_command::Grants;
use kiln_plugin::{
    bindings::LogSink,
    engine::PluginEngine,
    limits::{Limits, MAX_LOG_MESSAGE_BYTES},
    runner::{Call, Plugin},
};

#[test]
fn a_one_mebibyte_message_reaches_the_callback_cut_with_a_marker() {
    let logged = Arc::new(Mutex::new(Vec::new()));
    let sink: LogSink = {
        let logged = Arc::clone(&logged);
        Box::new(move |_, message| logged.lock().unwrap().push(message))
    };
    let mut plugin = Plugin::load_logging_to(
        PluginEngine::shared().unwrap(),
        include_str!("fixtures/hostile/log_big.wat").as_bytes(),
        "log-big",
        &Grants::new(),
        Limits::default(),
        sink,
    )
    .unwrap();
    plugin
        .call(Call::RunCommand {
            id: "fixture.run".into(),
            args: "{}".into(),
        })
        .unwrap();
    let logged = logged.lock().unwrap();
    assert_eq!(logged.len(), 1);
    let marker = format!("… [{} bytes dropped]", (1 << 20) - MAX_LOG_MESSAGE_BYTES);
    assert_eq!(logged[0].len(), MAX_LOG_MESSAGE_BYTES + marker.len());
    assert!(logged[0].capacity() < 2 * MAX_LOG_MESSAGE_BYTES);
    assert!(
        logged[0].ends_with(&marker),
        "{}",
        &logged[0][MAX_LOG_MESSAGE_BYTES..]
    );
}
