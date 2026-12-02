---
task_uid: "01m8n89mkazeyshje44v7hw0xp"
task: "T786"
rev: 1
type: "bugfix"
complexity: "s"
criteria:
  - id: "C1"
    text: "notebook_tests::trust_revocation::revoking_the_kernels_root_stops_it_and_its_queue: a kernel started in a trusted root for a file whose child folder is explicitly trusted; with a cell running and two queued, the root is made untrusted: the kernel process exits, the running and queued cells show Failed with one toast, and the next Run Cell starts a fresh kernel whose os.getcwd() is the child folder."
    required: true
    manual: false
  - id: "C2"
    text: "notebook_tests::trust_revocation::revoking_the_files_folder_stops_its_kernel: a kernel for a file whose folder inherits a trusted root's trust; with cells queued, the root is made untrusted: the kernel exits, the queue fails with one toast, the header offers Trust this folder, and a new run starts no process."
    required: true
    manual: false
  - id: "C3"
    text: "No queued cell is handed to a kernel whose recorded working folder is no longer trusted: notebook.rs records the kernel's folder on its File and File::dispatch checks trust::decided on it before each cell; every existing notebook_tests test still passes."
    required: true
    manual: false
---

# Notebook kernels stop when their folder loses trust: revocation reaches a running kernel and its queue (follow-up of T698 F16)

T698 review F16 (notebook.rs:490, 899, 944): Hub::run chooses the kernel's folder (the root if trusted, else the file's folder) only when the kernel starts. The trust::observe hook in Hub::new only calls refresh, and File::dispatch reuses a live kernel, so work, queued work included, keeps reaching a kernel in a folder that has since lost trust. Fix: record the kernel's working folder on File. In the trust observer, shut down any kernel whose folder is no longer trusted, and fail its running and queued runs through the existing dead-kernel path (one toast, as F13 did), so the next run starts where the run rule now says. Also check before each dispatch. The model is LSP's apply_trust in lsp.rs, which stops servers on revocation. Put the tests in the new crates/fe-workbench/src/notebook_tests/trust_revocation.rs, declared by `mod trust_revocation;` in notebook_tests.rs, using that file's existing helpers (open, until, dispatch, set_trust_file) and assert-style failures, and print os.getcwd() from a cell to check the folder. Put any new toast string in lens.ftl, as T698 did. Don't touch lsp_consent*.rs. Coordinate with T699, which also changes notebook.rs.
