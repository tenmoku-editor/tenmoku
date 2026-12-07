//! A kernel dies with its owner, even mid-cell and even when `Drop` never
//! runs: the owner is a helper process these tests kill or let exit.

use std::io::{BufRead as _, BufReader};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::{group_lives, setup, start};
use crate::notebook_kernel::StreamName;

/// Kills process group `group` when dropped, whatever the test's outcome.
struct Guard(Option<u32>);

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(group) = self.0 {
            // SAFETY: signals a group of processes this test started.
            unsafe { libc::kill(-libc::pid_t::try_from(group).unwrap(), libc::SIGKILL) };
        }
    }
}

/// Runs the ignored helper `name` in a process of its own, and its kernel's
/// pid, which it prints as `pid <n>`.
fn spawn_helper(name: &str) -> (std::process::Child, u32) {
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--ignored", "--nocapture"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let pid = lines.map_while(Result::ok).find_map(|line| {
        line.strip_prefix("pid ")
            .map(|pid| pid.trim().parse().unwrap())
    });
    match pid {
        Some(pid) => (child, pid),
        None => {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("the helper {name} never printed a pid");
        }
    }
}

/// Waits up to 5 s for process group `group` to be gone.
fn gone_soon(group: u32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    while group_lives(group) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    !group_lives(group)
}

#[test]
fn kernel_dies_when_its_owner_is_killed() {
    let (mut helper, pid) = spawn_helper("notebook_kernel::tests::owner_tests::busy_owner");
    let _guard = Guard(Some(pid));
    helper.kill().unwrap();
    helper.wait().unwrap();
    assert!(gone_soon(pid), "kernel group {pid} outlived its owner");
}

#[test]
fn kernel_dies_when_its_owner_exits_after_drop() {
    let (mut helper, pid) = spawn_helper("notebook_kernel::tests::owner_tests::dropping_owner");
    let _guard = Guard(Some(pid));
    helper.wait().unwrap();
    assert!(gone_soon(pid), "kernel group {pid} outlived its owner");
}

#[test]
fn kernel_dies_when_its_owner_exits_just_after_sending_a_cell() {
    let (mut helper, pid) = spawn_helper("notebook_kernel::tests::owner_tests::hasty_owner");
    let _guard = Guard(Some(pid));
    helper.wait().unwrap();
    assert!(gone_soon(pid), "kernel group {pid} outlived its owner");
}

/// A kernel running a cell that has a subprocess and sleeps: prints its pid.
fn busy_kernel() -> super::Kernel {
    let setup = setup();
    let (kernel, events) = start(&setup);
    let code = "import subprocess, time\nsubprocess.Popen(['sleep', '600'])\nprint('up', flush=True)\ntime.sleep(600)";
    kernel.execute(1, code, &setup.file, 1);
    loop {
        if let super::KernelEvent::Stream { name, .. } = super::next(&events) {
            assert_eq!(name, StreamName::Stdout);
            break;
        }
    }
    println!("pid {}", kernel.pid());
    // The helper's tempdir must outlive it; it ends with the process.
    std::mem::forget(setup);
    kernel
}

#[test]
#[ignore = "run by kernel_dies_when_its_owner_is_killed, as a process to kill"]
fn busy_owner() {
    let _kernel = busy_kernel();
    std::thread::sleep(Duration::from_secs(600));
}

#[test]
#[ignore = "run by kernel_dies_when_its_owner_exits_after_drop, as a process to exit"]
fn dropping_owner() {
    drop(busy_kernel());
    std::process::exit(0);
}

#[test]
#[ignore = "run by kernel_dies_when_its_owner_exits_just_after_sending_a_cell, as a process to exit"]
fn hasty_owner() {
    let setup = setup();
    let (kernel, _events) = start(&setup);
    println!("pid {}", kernel.pid());
    // Stdin closes as the cell may be starting: it never runs on, or is killed.
    kernel.execute(1, "import time\ntime.sleep(600)", &setup.file, 1);
    std::process::exit(0);
}
