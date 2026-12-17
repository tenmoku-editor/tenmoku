//! The Open Remote Host field's suggestions and validation.

use std::{fs, path::Path};

use fe_config::recent::{ProjectLocation, RecentList};

use crate::remote_connect_hosts::{
    ConfigHost, Source, TYPED_CAP, TypedHistory, config_hosts, parse_host, suggestions,
};

fn write(dir: &Path, name: &str, text: &str) {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn host(name: &str, hostname: Option<&str>) -> ConfigHost {
    ConfigHost {
        name: name.into(),
        hostname: hostname.map(Into::into),
    }
}

#[test]
fn config_hosts_follow_include() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "config",
        "Include conf.d/*.conf\nHost neon\n  HostName 10.0.0.5\nHost a b\n  HostName shared.example\nHost *\n  User x\nHost web-?\nHost !skip plain\n",
    );
    write(
        dir.path(),
        "conf.d/work.conf",
        "Host work\n  hostname=w.example\n",
    );
    write(dir.path(), "conf.d/skip.txt", "Host ignored\n");
    assert_eq!(
        config_hosts(&dir.path().join("config")),
        vec![
            host("work", Some("w.example")),
            host("neon", Some("10.0.0.5")),
            host("a", Some("shared.example")),
            host("b", Some("shared.example")),
            host("plain", None),
        ]
    );
}

#[test]
fn config_hostname_follows_context_through_includes() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "config",
        "Host a\nInclude only.conf\nHost a\n  HostName late\nHost c\nInclude other.conf\n  HostName c.example\nInclude [!x]y.conf\n",
    );
    write(dir.path(), "only.conf", "  HostName first\n");
    write(dir.path(), "other.conf", "Host d\n  HostName d.example\n");
    write(dir.path(), "xy.conf", "Host skipped\n");
    write(dir.path(), "ay.conf", "Host neg\n");
    assert_eq!(
        config_hosts(&dir.path().join("config")),
        vec![
            host("a", Some("first")),
            host("c", None),
            host("d", Some("d.example")),
            host("neg", None),
        ]
    );
}

#[test]
fn recent_host_keeps_its_config_hostname() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "config", "Host neon\n  HostName n.example\n");
    let mut recent = RecentList::default();
    recent.record_location(&ProjectLocation::parse("ssh://neon/srv").unwrap());
    let got = suggestions(
        &recent,
        &dir.path().join("config"),
        &TypedHistory::default(),
    );
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].source, Source::Recent);
    assert_eq!(got[0].hostname.as_deref(), Some("n.example"));
}

#[test]
fn suggestions_in_order() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "config",
        "Host neon\n  HostName n.example\nHost box\n",
    );
    let mut recent = RecentList::default();
    recent.record_location(&ProjectLocation::parse("ssh://me@old:22/srv").unwrap());
    recent.record_location(&ProjectLocation::parse("ssh://box/srv").unwrap());
    recent.record_folder(Path::new("/local"));
    let mut typed = TypedHistory::default();
    typed.record("typed1");
    typed.record("neon");
    let got: Vec<_> = suggestions(&recent, &dir.path().join("config"), &typed)
        .into_iter()
        .map(|s| (s.host, s.hostname, s.source))
        .collect();
    let s = |h: &str, n: Option<&str>, src| (h.to_owned(), n.map(str::to_owned), src);
    assert_eq!(
        got,
        vec![
            s("box", None, Source::Recent),
            s("me@old:22", None, Source::Recent),
            s("neon", Some("n.example"), Source::SshConfig),
            s("typed1", None, Source::Typed),
        ]
    );
}

#[test]
fn typed_history_persists() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state").join("typed-hosts.txt");
    let mut history = TypedHistory::load(&path);
    assert!(history.hosts.is_empty());
    for i in 0..TYPED_CAP + 5 {
        history.record(&format!("h{i}"));
    }
    history.record("h10");
    history.save(&path).unwrap();
    let loaded = TypedHistory::load(&path);
    assert_eq!(loaded.hosts.len(), TYPED_CAP);
    assert_eq!(loaded.hosts[0], "h10");
    assert_eq!(loaded.hosts[1], format!("h{}", TYPED_CAP + 4));
    assert_eq!(loaded, history);
}

#[test]
fn parse_host_accepts_ssh_hosts() {
    for text in ["neon", "me@box", "me@box:2222"] {
        let got = parse_host(text).unwrap();
        assert_eq!((got.host.as_str(), got.folder), (text, None));
    }
    let got = parse_host("ssh://me@box:2222/srv/app").unwrap();
    assert_eq!(got.host, "me@box:2222");
    assert_eq!(got.folder.as_deref(), Some("/srv/app"));
}

#[test]
fn parse_host_refuses_the_rest() {
    for text in ["", "  ", "a b", "http://x", "-oProxy"] {
        assert!(parse_host(text).is_err(), "{text:?}");
    }
}
