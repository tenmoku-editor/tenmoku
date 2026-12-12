//! macOS: `lsof -nP -iTCP -sTCP:LISTEN`, in its field output (`-F pcn`),
//! for the listeners and the processes that hold them, and `ps` for each
//! process's parent, asked only when there's a listener to place.

use super::{bind_of, tree};
use fe_remote_proto::Listening;
use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::process::{Command, Output, Stdio};

pub(super) fn listening(roots: &[u32]) -> io::Result<Vec<Listening>> {
    let lsof =
        run(Command::new("/usr/sbin/lsof").args(["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pcn"]))?;
    // lsof exits 1 when nothing matches, and may with a warning about a
    // file it couldn't look at while still listing the rest.
    if lsof.stdout.is_empty() && !lsof.status.success() && lsof.status.code() != Some(1) {
        return Err(failed("lsof", &lsof));
    }
    let found = listeners(&String::from_utf8_lossy(&lsof.stdout));
    if found.is_empty() {
        return Ok(found);
    }
    let ps = run(Command::new("/bin/ps").args(["-A", "-o", "pid=,ppid="]))?;
    if !ps.status.success() {
        return Err(failed("ps", &ps));
    }
    let tree = tree(roots, &parents(&String::from_utf8_lossy(&ps.stdout)));
    Ok(found
        .into_iter()
        .filter(|l| tree.contains(&l.pid))
        .collect())
}

fn run(command: &mut Command) -> io::Result<Output> {
    command
        .stdin(Stdio::null())
        .output()
        .map_err(|e| io::Error::new(e.kind(), format!("can't run {command:?}: {e}")))
}

fn failed(what: &str, output: &Output) -> io::Error {
    io::Error::other(format!(
        "{what} failed ({}): {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// The listeners in lsof's field output that a forward reaches: a `p` line
/// starts a process, its `c` names it, and each `n` after is one of its
/// sockets' addresses (`127.0.0.1:5173`, `*:5173`, `[::1]:5173`).
pub(super) fn listeners(fields: &str) -> Vec<Listening> {
    let mut found = Vec::new();
    let mut pid = None;
    let mut process = None;
    for line in fields.lines() {
        let Some((tag, value)) = line.split_at_checked(1) else {
            continue;
        };
        match tag {
            "p" => {
                pid = value.parse::<u32>().ok();
                process = None;
            }
            "c" => process = Some(value.to_owned()),
            "n" => {
                let (Some(pid), Some((ip, port))) = (pid, value.rsplit_once(':')) else {
                    continue;
                };
                let ip = match ip {
                    "*" => Some(IpAddr::from([0, 0, 0, 0])),
                    ip => ip
                        .trim_start_matches('[')
                        .trim_end_matches(']')
                        .parse()
                        .ok(),
                };
                let (Some(bind), Ok(port)) = (ip.and_then(bind_of), port.parse::<u16>()) else {
                    continue;
                };
                found.push(Listening {
                    port,
                    bind,
                    pid,
                    process: process.clone(),
                });
            }
            _ => {}
        }
    }
    found
}

/// `ps -o pid=,ppid=`'s lines as each process's parent.
pub(super) fn parents(ps: &str) -> HashMap<u32, u32> {
    ps.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let pid = words.next()?.parse().ok()?;
            let parent = words.next()?.parse().ok()?;
            Some((pid, parent))
        })
        .collect()
}
