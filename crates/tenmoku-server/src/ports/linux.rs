//! Linux: the listening sockets in `/proc/net/tcp` and `/proc/net/tcp6`,
//! by inode, and the tree's processes that hold one, by the links in
//! `/proc/<pid>/fd`. Each process's parent is the fourth field of its
//! `/proc/<pid>/stat`.

use super::{bind_of, tree};
use fe_remote_proto::{Bind, Listening};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// `st` of a socket in `LISTEN` (the kernel's `TCP_LISTEN`).
const LISTEN: &str = "0A";

pub(super) fn listening(roots: &[u32]) -> io::Result<Vec<Listening>> {
    let mut sockets = HashMap::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        match fs::read_to_string(table) {
            Ok(text) => sockets.extend(listeners(&text)),
            // No IPv6 on this host.
            Err(e) if e.kind() == io::ErrorKind::NotFound && table.ends_with('6') => {}
            Err(e) => return Err(io::Error::new(e.kind(), format!("can't read {table}: {e}"))),
        }
    }
    if sockets.is_empty() {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for pid in tree(roots, &parents()?) {
        // A process that has gone, or can't be read, holds nothing here.
        let Ok(fds) = fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        let mut process = None;
        for fd in fds.flatten() {
            let Ok(link) = fs::read_link(fd.path()) else {
                continue;
            };
            let Some(&(port, bind)) =
                socket_inode(&link.to_string_lossy()).and_then(|inode| sockets.get(&inode))
            else {
                continue;
            };
            let process = process
                .get_or_insert_with(|| {
                    fs::read_to_string(format!("/proc/{pid}/comm"))
                        .ok()
                        .map(|comm| comm.trim_end().to_owned())
                })
                .clone();
            found.push(Listening {
                port,
                bind,
                pid,
                process,
            });
        }
    }
    Ok(found)
}

/// Every process's parent, from `/proc/<pid>/stat`.
fn parents() -> io::Result<HashMap<u32, u32>> {
    let mut parents = HashMap::new();
    for entry in fs::read_dir("/proc")?.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        if let Some(parent) = fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|stat| parent_of(&stat))
        {
            parents.insert(pid, parent);
        }
    }
    Ok(parents)
}

/// The parent's pid in a `/proc/<pid>/stat`: the field after the state,
/// which follows the command's closing parenthesis (the command may hold
/// spaces and parentheses itself).
pub(super) fn parent_of(stat: &str) -> Option<u32> {
    let (_, after) = stat.rsplit_once(')')?;
    after.split_whitespace().nth(1)?.parse().ok()
}

/// `socket:[<inode>]`'s inode.
pub(super) fn socket_inode(link: &str) -> Option<u64> {
    link.strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// The listening sockets of a `/proc/net/tcp` or `tcp6` table that a
/// forward reaches, by inode: their ports and binds.
pub(super) fn listeners(table: &str) -> HashMap<u64, (u16, Bind)> {
    let mut found = HashMap::new();
    // The first line names the columns.
    for line in table.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (Some(local), Some(&state), Some(inode)) =
            (fields.get(1), fields.get(3), fields.get(9))
        else {
            continue;
        };
        if state != LISTEN {
            continue;
        }
        let Some((ip, port)) = local.split_once(':') else {
            continue;
        };
        let (Some(ip), Ok(port), Ok(inode)) = (
            address(ip),
            u16::from_str_radix(port, 16),
            inode.parse::<u64>(),
        ) else {
            continue;
        };
        // Inode 0 is a socket no process holds any more.
        if inode == 0 {
            continue;
        }
        if let Some(bind) = bind_of(ip) {
            found.insert(inode, (port, bind));
        }
    }
    found
}

/// An address as the tables print it: each 32-bit word of it in hex, in
/// this machine's byte order.
fn address(hex: &str) -> Option<IpAddr> {
    let word = |i: usize| -> Option<[u8; 4]> {
        let text = hex.get(i * 8..i * 8 + 8)?;
        Some(u32::from_str_radix(text, 16).ok()?.to_ne_bytes())
    };
    match hex.len() {
        8 => Some(IpAddr::V4(Ipv4Addr::from(word(0)?))),
        32 => {
            let mut bytes = [0; 16];
            for i in 0..4 {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&word(i)?);
            }
            Some(IpAddr::V6(Ipv6Addr::from(bytes)))
        }
        _ => None,
    }
}
