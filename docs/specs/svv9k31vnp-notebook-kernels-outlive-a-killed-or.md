---
task_uid: "01m96sd0386ygn00svv9k31vnp"
task: "T2382"
rev: 1
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "Regression notebook_kernel::tests::owner_tests::kernel_dies_when_its_owner_is_killed, in new src/notebook_kernel_tests/owner_tests.rs declared from notebook_kernel_tests.rs by #[path] (that file's diff is only the mod line), base APIs only, reusing super::{setup,start,group_lives}: an #[ignore] helper, re-run in its own process as persist_tests.rs:313 run_alone does (current_exe --exact .. --ignored), starts a Kernel, runs a cell that Popens 'sleep 600', prints, then time.sleep(600), and prints the kernel pid once that cell's stream arrives; the test SIGKILLs the helper and asserts group_lives(pid) is false within 5 s. A guard SIGKILLs the group whatever the outcome, so a failing run leaks nothing. It fails at base."
    required: true
    manual: false
  - id: "C2"
    text: "owner_tests::kernel_dies_when_its_owner_exits_after_drop: the helper drops a Kernel mid-cell and calls std::process::exit(0) at once; the kernel's group is gone within 5 s."
    required: true
    manual: false
  - id: "C3"
    text: "notebook_kernel.py reads the protocol stdin on a daemon thread, so EOF is seen mid-cell. On EOF, on Unix it SIGKILLs its own process group when it leads one; on Windows it exits (the job ends the rest). EOF while idle still flushes and exits 0. No parent-pid polling and no Linux-only PR_SET_PDEATHSIG."
    required: true
    manual: false
  - id: "C4"
    text: "The existing notebook_kernel::tests, notebook_tests and notebook_images_tests pass unchanged (shutdown, interrupt, the Died causes and statuses)."
    required: true
    manual: false
  - id: "C5"
    text: "The 'Its process' section of notebook_kernel.rs's module doc says the kernel ends itself and its group when its stdin closes, so it dies with its owner even when Drop never runs."
    required: true
    manual: false
  - id: "C6"
    text: "manual: after cargo nextest run -p fe-workbench -E 'test(/notebook/)', pgrep -f notebook_kernel- finds no process."
    required: true
    manual: false
---

# Notebook kernels outlive a killed or exiting owner: a busy cell never reads its stdin's end, so test kernels orphan to pid 1 and hold the pipeline slots
