//! Detected ports on Linux (D § 8, "Detected"): channel 7 reports the TCP
//! listeners of the session's process tree, found through
//! `/proc/net/tcp{,6}` and each process's `/proc/<pid>/fd`, every 2 s.
//! Each test's listener is `perl`, a child of the `sh` the session started
//! ([`tenmoku_server::testing::port_checks`] has the checks).

#![cfg(target_os = "linux")]

use fe_remote_proto::testing::watchdog;
use tenmoku_server::testing::port_checks;

#[test]
fn a_loopback_listener_in_a_child_is_reported() {
    let _watchdog = watchdog();
    port_checks::a_loopback_listener_in_a_child_is_reported();
}

#[test]
fn an_ipv6_loopback_listener_is_reported() {
    let _watchdog = watchdog();
    port_checks::an_ipv6_loopback_listener_is_reported();
}

#[test]
fn a_wildcard_listener_is_reported() {
    let _watchdog = watchdog();
    port_checks::a_wildcard_listener_is_reported();
}

#[test]
fn a_listener_outside_the_sessions_tree_isnt_reported_and_a_closed_one_goes() {
    let _watchdog = watchdog();
    port_checks::a_listener_outside_the_sessions_tree_isnt_reported_and_a_closed_one_goes();
}
