//! What the host's answers are read as: which listeners count, and which
//! processes are the session's. The listeners themselves are
//! tests/port_detect_linux.rs's and tests/port_detect_macos.rs's.

use super::{merged, tree};
use fe_remote_proto::{Bind, Listening};
use std::collections::HashMap;

fn at(port: u16, bind: Bind, pid: u32) -> Listening {
    Listening {
        port,
        bind,
        pid,
        process: None,
    }
}

#[test]
fn the_tree_is_the_roots_and_everything_below_them() {
    // 1 ─ 10 ─ 11 ─ 12, and 1 ─ 20, a stranger.
    let parents = HashMap::from([(10, 1), (11, 10), (12, 11), (20, 1)]);
    let mut found: Vec<u32> = tree(&[10], &parents).into_iter().collect();
    found.sort_unstable();
    assert_eq!(found, [10, 11, 12]);
}

#[test]
fn a_port_on_both_loopback_and_every_address_is_one_wildcard() {
    let found = merged(vec![
        at(8080, Bind::Loopback, 7),
        at(3000, Bind::Loopback, 7),
        at(8080, Bind::Wildcard, 7),
    ]);
    assert_eq!(
        found,
        [at(3000, Bind::Loopback, 7), at(8080, Bind::Wildcard, 7)]
    );
}

#[cfg(target_os = "linux")]
mod linux {
    use super::super::linux::{listeners, parent_of, socket_inode};
    use fe_remote_proto::Bind;

    #[test]
    fn listeners_are_read_from_the_tcp_tables() {
        let tcp = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:1435 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 111 1 0 100 0 0 10 0
   1: 00000000:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 222 1 0 100 0 0 10 0
   2: 0101A8C0:0050 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 333 1 0 100 0 0 10 0
   3: 0100007F:1F90 0100007F:D431 01 00000000:00000000 00:00000000 00000000  1000        0 444 1 0 100 0 0 10 0";
        let mut found: Vec<_> = listeners(tcp).into_iter().collect();
        found.sort_unstable_by_key(|(inode, _)| *inode);
        // 192.168.1.1 isn't reached by a forward; 444 is a connection.
        assert_eq!(
            found,
            [(111, (5173, Bind::Loopback)), (222, (3000, Bind::Wildcard))]
        );
    }

    #[test]
    fn ipv6_listeners_are_read_word_by_word() {
        let tcp6 = "  sl  local_address                         remote_address                        st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 00000000000000000000000001000000:1435 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 555 1 0 100 0 0 10 0
   1: 00000000000000000000000000000000:0BB8 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 666 1 0 100 0 0 10 0
   2: 0000000000000000FFFF00000100007F:1F90 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 777 1 0 100 0 0 10 0";
        let mut found: Vec<_> = listeners(tcp6).into_iter().collect();
        found.sort_unstable_by_key(|(inode, _)| *inode);
        assert_eq!(
            found,
            [
                (555, (5173, Bind::Loopback)),
                (666, (3000, Bind::Wildcard)),
                (777, (8080, Bind::Loopback)),
            ]
        );
    }

    #[test]
    fn a_stat_line_names_the_parent_after_the_command() {
        assert_eq!(parent_of("42 (my (odd) cmd) S 7 42 42 0 -1"), Some(7));
        assert_eq!(socket_inode("socket:[12345]"), Some(12345));
        assert_eq!(socket_inode("pipe:[12345]"), None);
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use super::super::macos::{listeners, parents};
    use super::at;
    use fe_remote_proto::{Bind, Listening};
    use std::collections::HashMap;

    #[test]
    fn listeners_are_read_from_lsofs_fields() {
        let fields = "p501\ncnode\nf23\nn127.0.0.1:5173\nf24\nn[::1]:5173\n\
                      p502\ncpython3\nf3\nn*:8000\nf4\nn192.168.1.5:9000\nf5\nn[::]:8001\n";
        let found = listeners(fields);
        let named = |port, bind, pid, process: &str| Listening {
            process: Some(process.into()),
            ..at(port, bind, pid)
        };
        assert_eq!(
            found,
            [
                named(5173, Bind::Loopback, 501, "node"),
                named(5173, Bind::Loopback, 501, "node"),
                named(8000, Bind::Wildcard, 502, "python3"),
                named(8001, Bind::Wildcard, 502, "python3"),
            ]
        );
    }

    #[test]
    fn ps_lines_are_each_processs_parent() {
        assert_eq!(
            parents("    1     0\n  501     1\n  502   501\n"),
            HashMap::from([(1, 0), (501, 1), (502, 501)])
        );
    }
}
