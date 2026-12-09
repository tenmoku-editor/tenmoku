//! Fetching, pulling and pushing, through the `git` executable (see
//! [`crate::cli`]), so remotes, credential helpers and `ssh` behave as in a
//! terminal. Every call blocks until git exits, which can take as long as the
//! network does; callers run it off the UI thread.
//!
//! Git gets no stdin, and never prompts on a terminal. Without an
//! [`Askpass`] ([`Repo::set_askpass`]) nothing here waits on a prompt:
//! askpass prompts are off too, and `ssh` runs in batch mode unless the user
//! configured their own ssh command, which runs in a session of its own, with
//! no terminal and `SSH_ASKPASS_REQUIRE=never`. A remote that wants credentials it
//! can't get fails with [`RemoteError::Auth`]. With one, git's prompts, and
//! ssh's unless the user's ssh command is their own, go to it instead (see
//! [`crate::askpass`]), and one cancelled fails the same way.
//!
//! A signer, or the command that finds its key, may ask for a passphrase, so
//! nothing here can sign: pulls pass `--no-gpg-sign` and turn
//! `commit.gpgSign` off for every command they run, pushes pass `--no-signed`,
//! and pushes never run anything in a submodule, where git would use the
//! submodule's own config: a configured `push.recurseSubmodules=check` is
//! kept, and recursive pushing becomes a check. A pull that would make a signed commit and a
//! push with `push.gpgSign` on are [`RemoteError::Failed`] before git runs them.
//! Signature verification (`merge.verifySignatures`) works as configured.
//! Pulls don't recurse into submodules either, so they never stash or rebase
//! in one. Hooks are the user's, and run as they would in a terminal.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Output;

use kiln_l10n::verbatim;

use crate::askpass::Askpass;
use crate::cli::{Access, Start, run, run_raw, run_raw_with};
use crate::{GitError, RefNamespace, Repo};

/// The commits [`Repo::fetch_pull_request`] fetched, as full ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRefs {
    /// The pull request's head.
    pub head: String,
    /// The branch it's to be merged into, as the remote has it.
    pub base: String,
    /// Where `head` forked from `base`; `None` when they share no history (or
    /// a shallow clone doesn't reach it).
    pub merge_base: Option<String>,
}

/// The refs pull request `number` is fetched into.
fn pull_request_namespace(number: u32) -> RefNamespace {
    RefNamespace::new(&format!(verbatim!("refs/tenmoku/pr/{}"), number))
        .expect("a number is a ref component")
}

/// How [`Repo::pull`] brings in the upstream's commits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PullMode {
    /// Merge them, fast-forwarding when possible (`git pull --no-rebase --ff`).
    Merge,
    /// Replay local commits on top of them (`git pull --rebase`).
    Rebase,
    /// Fast-forward only (`git pull --ff-only`).
    FastForwardOnly,
}

/// Why a fetch, pull or push didn't happen, or stopped part way.
#[derive(Debug, thiserror::Error)]
pub enum RemoteError {
    /// HEAD's branch has no upstream remote and there is no `origin`.
    #[error("{}", kiln_l10n::tr!("git-remote-none"))]
    NoRemote,
    /// HEAD's branch has no upstream to pull from or push to.
    #[error("{}", kiln_l10n::tr!("git-remote-no-upstream"))]
    NoUpstream,
    /// HEAD isn't on a branch.
    #[error("{}", kiln_l10n::tr!("git-remote-detached"))]
    Detached,
    /// The pull stopped on conflicts in these files (absolute paths); the merge
    /// or rebase is left in progress for the user to resolve.
    #[error("{}", kiln_l10n::tr!("git-remote-conflicts", count = paths.len()))]
    Conflicts { paths: Vec<PathBuf> },
    /// A fast-forward-only pull found local commits the upstream doesn't have.
    /// Nothing was changed.
    #[error("{}", kiln_l10n::tr!("git-remote-not-fast-forward"))]
    NotFastForward,
    /// The remote refused the push: it has commits the local branch doesn't
    /// (or a lease went stale). `output` is all git printed.
    #[error("{}", kiln_l10n::tr!("git-remote-rejected", output = output.as_str()))]
    Rejected { output: String },
    /// The remote wanted credentials git couldn't get without a prompt (or
    /// with one, cancelled, which stops git), or refused them. `output` is
    /// all git printed, or for a cancel that stopped git before it said
    /// anything, that it was cancelled.
    #[error("{}", kiln_l10n::tr!("git-remote-auth", output = output.as_str()))]
    Auth { output: String },
    /// Git failed for another reason, and `output` is all it printed; or it
    /// wasn't run because it would have signed, and `output` says so.
    #[error("{}", kiln_l10n::tr!("git-remote-failed", output = output.as_str()))]
    Failed { output: String },
    #[error(transparent)]
    Git(#[from] GitError),
}

/// What git prints when a remote wants credentials it can't get or refuses
/// them.
const AUTH_MARKERS: &[&str] = &[
    "Authentication failed",
    "could not read Username",
    "could not read Password",
    "Permission denied (",
];

impl Repo {
    /// Has fetches, pulls and pushes ask for the credentials git can't find
    /// through `askpass`, or, with `None`, never ask (as a new `Repo`
    /// doesn't). Ignored on Windows.
    pub fn set_askpass(&mut self, askpass: Option<Askpass>) {
        self.askpass = askpass;
    }

    /// The remote [`Repo::fetch`] fetches: HEAD's upstream's, or `origin`
    /// when HEAD's branch has none or HEAD is detached; `None` with neither.
    pub fn fetch_remote(&self) -> Result<Option<String>, RemoteError> {
        let upstream = match self.branch()? {
            Some(branch) => self.upstream_of(&branch)?,
            None => None,
        };
        Ok(match upstream {
            Some((remote, _)) => Some(remote),
            None if self.remotes()?.iter().any(|name| name == "origin") => {
                Some("origin".to_owned())
            }
            None => None,
        })
    }

    /// Fetches HEAD's upstream remote, or `origin` when HEAD's branch has none
    /// or HEAD is detached, deleting remote-tracking branches gone from the
    /// remote when `prune` (otherwise `fetch.prune` decides). `FETCH_HEAD`
    /// isn't written.
    pub fn fetch(&self, prune: bool) -> Result<(), RemoteError> {
        let remote = self.fetch_remote()?.ok_or(RemoteError::NoRemote)?;
        let mut args: Vec<OsString> = ["fetch", "-q", "--no-write-fetch-head"]
            .map(OsString::from)
            .into();
        if prune {
            args.push("--prune".into());
        }
        args.extend(["--".into(), (&remote).into()]);
        let output = self.run_remote(&remote, &args)?;
        outcome(output)
    }

    /// Fetches pull request `number`'s head (`refs/pull/<number>/head`, as
    /// GitHub serves it) and `base_branch` from `remote` into
    /// `refs/tenmoku/pr/<number>/head` and `/base`, moving them wherever the
    /// remote's now are. No tags, remote-tracking branches, `FETCH_HEAD` or
    /// submodules are fetched or written, and nothing is checked out, so none
    /// of the pull request's files reach the working tree. A `base_branch`
    /// that can't name a branch, or a ref the remote lacks, is
    /// [`RemoteError::Failed`].
    pub fn fetch_pull_request(
        &self,
        remote: &str,
        number: u32,
        base_branch: &str,
    ) -> Result<PullRefs, RemoteError> {
        let base_ref = format!(verbatim!("refs/heads/{}"), base_branch);
        // `RefNamespace` drops a trailing `/`; a `:` or `*`, which it refuses,
        // would change what the refspec means.
        if base_branch.ends_with(['/', '.']) || RefNamespace::new(&base_ref).is_none() {
            return Err(RemoteError::Failed {
                output: kiln_l10n::tr!("git-switch-invalid-name").to_string(),
            });
        }
        let namespace = pull_request_namespace(number);
        let head = format!(verbatim!("{}/head"), namespace.as_str());
        let base = format!(verbatim!("{}/base"), namespace.as_str());
        // An empty `--refmap` keeps the remote's configured refspecs from
        // also moving its remote-tracking branch, which a later
        // `--force-with-lease` trusts to be what the user has seen.
        let mut args: Vec<OsString> = [
            "fetch",
            "-q",
            "--no-tags",
            "--no-write-fetch-head",
            "--no-recurse-submodules",
            // `fetch.prune` and `fetch.pruneTags` would delete local tags and
            // branches the remote lacks.
            "--no-prune",
            "--refmap=",
            "--end-of-options",
            remote,
        ]
        .map(OsString::from)
        .into();
        args.push(format!(verbatim!("+refs/pull/{}/head:{}"), number, head).into());
        args.push(format!(verbatim!("+{}:{}"), base_ref, base).into());
        outcome(self.run_remote(remote, &args)?)?;
        let head = self.resolve_commit(&head)?;
        let base = self.resolve_commit(&base)?;
        let merge_base = self.merge_base(&base, &head)?;
        Ok(PullRefs {
            head,
            base,
            merge_base,
        })
    }

    /// Deletes the refs [`Repo::fetch_pull_request`] wrote for `number`, and
    /// returns how many there were.
    pub fn delete_pull_request_refs(&self, number: u32) -> Result<usize, GitError> {
        self.delete_namespace(&pull_request_namespace(number))
    }

    /// The best common ancestor of commits `a` and `b` (ids, ref names or
    /// anything else that names one), as a full id; `None` when they share no
    /// history.
    pub fn merge_base(&self, a: &str, b: &str) -> Result<Option<String>, GitError> {
        let args = [
            "merge-base".to_owned(),
            self.resolve_commit(a)?,
            self.resolve_commit(b)?,
        ]
        .map(OsString::from);
        let output = run_raw(&self.workdir, Access::Read, &args, None, &[])?;
        // Exit 1: no common ancestor.
        match output.status.code() {
            Some(0) => Ok(non_empty(&output.stdout)),
            Some(1) => Ok(None),
            _ => Err(command_error(&args, &output)),
        }
    }

    /// Fetches HEAD's upstream and brings its commits into HEAD's branch as
    /// `mode` says. Local changes are never stashed: those the pull would
    /// overwrite stop it, with [`RemoteError::Failed`]. Submodules aren't
    /// updated. Nothing is signed (`--no-gpg-sign` beats `commit.gpgSign` and
    /// `branch.<name>.mergeOptions`, and `-c commit.gpgSign=false` reaches the
    /// `git am` an apply-backend rebase runs): when the merge or rebase would
    /// sign its commits, one that needs a new commit is [`RemoteError::Failed`]
    /// with nothing changed, and a fast-forward goes ahead. A merge would sign
    /// as `commit.gpgSign` and `branch.<name>.mergeOptions` say, a rebase as
    /// `commit.gpgSign` says. Signatures are verified as configured.
    pub fn pull(&self, mode: PullMode) -> Result<(), RemoteError> {
        let branch = self.branch()?.ok_or(RemoteError::Detached)?;
        let Some((remote, _)) = self.upstream_of(&branch)? else {
            return Err(RemoteError::NoUpstream);
        };
        let signs = self.signs_commits(&branch, mode)?;
        let mut args: Vec<OsString> = [
            "-c",
            "commit.gpgSign=false",
            "pull",
            "-q",
            "--no-edit",
            "--no-autostash",
            "--no-recurse-submodules",
            "--no-gpg-sign",
        ]
        .map(OsString::from)
        .into();
        let flags: &[&str] = match mode {
            _ if signs => &["--no-rebase", "--ff-only"],
            PullMode::Merge => &["--no-rebase", "--ff"],
            PullMode::Rebase => &["--rebase"],
            PullMode::FastForwardOnly => &["--no-rebase", "--ff-only"],
        };
        args.extend(flags.iter().map(OsString::from));
        let output = self.run_remote(&remote, &args)?;
        // Checked on success too, in case something left the merge half done.
        let paths = self.unmerged_paths()?;
        if !paths.is_empty() {
            return Err(RemoteError::Conflicts { paths });
        }
        if !output.status.success()
            && String::from_utf8_lossy(&output.stderr).contains("Not possible to fast-forward")
        {
            if signs {
                return Err(RemoteError::Failed {
                    output: kiln_l10n::tr!("git-signing-commit").to_string(),
                });
            }
            if mode == PullMode::FastForwardOnly {
                return Err(RemoteError::NotFastForward);
            }
        }
        outcome(output)
    }

    /// Pushes HEAD's branch to its upstream branch, with `--force-with-lease`
    /// when `force_with_lease` (never a plain `--force`): the remote branch is
    /// replaced only if it's still where the last fetch saw it. Nothing is
    /// signed, and no submodule is pushed (see the module docs).
    pub fn push(&self, force_with_lease: bool) -> Result<(), RemoteError> {
        let Some((remote, merge)) = self.upstream()? else {
            return Err(RemoteError::NoUpstream);
        };
        let mut args = self.push_args()?;
        if force_with_lease {
            args.push("--force-with-lease".into());
        }
        args.extend([
            "--".into(),
            (&remote).into(),
            format!("HEAD:{merge}").into(),
        ]);
        let output = self.run_remote(&remote, &args)?;
        outcome(output)
    }

    /// Force-pushes `commit` to `merge`, a full ref name, on `remote`, with
    /// `--force-with-lease`, as [`Repo::push`] does. It reads neither HEAD nor
    /// the upstream config, so what the caller confirmed is what's pushed, even
    /// if the branch is switched meanwhile. Nothing is signed, and no submodule
    /// is pushed (see the module docs).
    pub fn force_push_commit(
        &self,
        commit: &str,
        remote: &str,
        merge: &str,
    ) -> Result<(), RemoteError> {
        let mut args = self.push_args()?;
        args.push("--force-with-lease".into());
        args.extend([
            "--".into(),
            remote.into(),
            format!("{commit}:{merge}").into(),
        ]);
        let output = self.run_remote(remote, &args)?;
        outcome(output)
    }

    /// Pushes HEAD's branch to a branch of the same name on `remote` and makes
    /// that its upstream (`git push -u <remote> HEAD`). Nothing is signed, and
    /// no submodule is pushed (see the module docs).
    pub fn publish(&self, remote: &str) -> Result<(), RemoteError> {
        self.branch()?.ok_or(RemoteError::Detached)?;
        let mut args = self.push_args()?;
        args.extend(["-u", "--", remote, "HEAD"].map(OsString::from));
        let output = self.run_remote(remote, &args)?;
        outcome(output)
    }

    /// Whether a pull in `mode` on `branch` signs its commits. A merge reads
    /// `commit.gpgSign`, then `branch.<name>.mergeOptions` as git parses it,
    /// later options overriding earlier ones. A rebase ignores mergeOptions
    /// and reads `commit.gpgSign` alone. A fast-forward never signs.
    pub(crate) fn signs_commits(&self, branch: &str, mode: PullMode) -> Result<bool, GitError> {
        if mode == PullMode::FastForwardOnly {
            return Ok(false);
        }
        let mut signs = self.config_bool("commit.gpgSign")?;
        if mode == PullMode::Merge {
            let options = self.config(&format!("branch.{branch}.mergeOptions"))?;
            let Some(tokens) = split_cmdline(options.as_deref().unwrap_or("")) else {
                // Unterminated quote: the policy can't be told.
                return Ok(true);
            };
            signs = merge_options_sign(&tokens, signs);
        }
        Ok(signs)
    }

    /// `git push` and its options shared by push and publish. The push is
    /// unsigned (`--no-signed`): `push.gpgSign` true, as git reads a boolean,
    /// is [`RemoteError::Failed`], and `if-asked` pushes unsigned, as it would
    /// to a server that doesn't ask.
    ///
    /// Git pushes a submodule with the submodule's own config, which could
    /// sign or run a key command, so every push says how to treat submodules:
    /// when the config would check or push them (`check`, `on-demand`, `only`,
    /// `submodule.recurse`), it only checks them (`--recurse-submodules=check`),
    /// so a submodule commit its remote lacks makes the push fail and nothing
    /// runs in the submodule; otherwise `--recurse-submodules=no`. A configured
    /// check is kept; on-demand and only are never passed.
    fn push_args(&self) -> Result<Vec<OsString>, RemoteError> {
        let signs = match self.config_get(&["config", "--get", "push.gpgSign"])? {
            None => false,
            Some(value) if value.eq_ignore_ascii_case("if-asked") => false,
            Some(_) => self.config_bool("push.gpgSign")?,
        };
        if signs {
            return Err(RemoteError::Failed {
                output: kiln_l10n::tr!("git-signing-push").to_string(),
            });
        }
        let recurse = if self.push_checks_submodules()? {
            "--recurse-submodules=check"
        } else {
            "--recurse-submodules=no"
        };
        Ok(["push", "-q", "--no-signed", recurse]
            .map(OsString::from)
            .into())
    }

    /// Whether a plain `git push` would check or push submodules: as git reads
    /// `push.recurseSubmodules` (`check`, `on-demand` or `only`) and
    /// `submodule.recurse` (true), in config order with the last one deciding.
    /// A value git can't parse counts; git then fails anyway.
    fn push_checks_submodules(&self) -> Result<bool, GitError> {
        let args = [
            "config",
            "-z",
            "--get-regexp",
            r"^(push\.recursesubmodules|submodule\.recurse)$",
        ]
        .map(OsString::from);
        let output = run_raw(&self.workdir, Access::Read, &args, None, &[])?;
        // Exit 1: neither key is set.
        match output.status.code() {
            Some(0) => {}
            Some(1) => return Ok(false),
            _ => return Err(command_error(&args, &output)),
        }
        let mut recurses = false;
        // Each entry is `key\nvalue`, or just `key` when it has no value.
        for entry in output.stdout.split(|&byte| byte == 0) {
            let entry = String::from_utf8_lossy(entry);
            let (key, value) = match entry.split_once('\n') {
                Some((key, value)) => (key, Some(value)),
                None => (&*entry, None),
            };
            match key {
                // Git's false values don't check or push submodules.
                "push.recursesubmodules" => recurses = value.is_none_or(parse_bool),
                "submodule.recurse" => recurses = value.is_none_or(parse_bool),
                _ => {}
            }
        }
        Ok(recurses)
    }

    /// HEAD's branch's upstream remote and the branch's full name there
    /// (`refs/heads/main`); `None` when it has none. Detached HEAD is
    /// [`RemoteError::Detached`].
    fn upstream(&self) -> Result<Option<(String, String)>, RemoteError> {
        let branch = self.branch()?.ok_or(RemoteError::Detached)?;
        Ok(self.upstream_of(&branch)?)
    }

    fn upstream_of(&self, branch: &str) -> Result<Option<(String, String)>, GitError> {
        let remote = self.config(&format!("branch.{branch}.remote"))?;
        let merge = self.config(&format!("branch.{branch}.merge"))?;
        Ok(remote.zip(merge))
    }

    /// HEAD's branch by its short name, `None` when HEAD is detached.
    pub(crate) fn branch(&self) -> Result<Option<String>, GitError> {
        let args = ["symbolic-ref", "-q", "HEAD"].map(OsString::from);
        let output = run_raw(&self.workdir, Access::Read, &args, None, &[])?;
        // Exit 1: HEAD isn't a symbolic ref.
        match output.status.code() {
            Some(0) => Ok(non_empty(&output.stdout).map(|name| {
                name.strip_prefix("refs/heads/")
                    .map_or(name.clone(), str::to_owned)
            })),
            Some(1) => Ok(None),
            _ => Err(command_error(&args, &output)),
        }
    }

    /// The value of config `key`, `None` when unset or empty.
    fn config(&self, key: &str) -> Result<Option<String>, GitError> {
        Ok(self
            .config_get(&["config", "--get", key])?
            .filter(|value| !value.is_empty()))
    }

    /// Whether boolean config `key` is set and true.
    fn config_bool(&self, key: &str) -> Result<bool, GitError> {
        let value = self.config_get(&["config", "--type=bool", "--get", key])?;
        Ok(value.as_deref() == Some("true"))
    }

    /// What a `git config --get` prints, trimmed (empty for a key with no
    /// value); `None` when the key isn't set.
    fn config_get(&self, args: &[&str]) -> Result<Option<String>, GitError> {
        let args = args.iter().map(OsString::from).collect::<Vec<_>>();
        let output = run_raw(&self.workdir, Access::Read, &args, None, &[])?;
        // Exit 1: the key isn't set.
        match output.status.code() {
            Some(0) => Ok(Some(
                String::from_utf8_lossy(&output.stdout).trim().to_owned(),
            )),
            Some(1) => Ok(None),
            _ => Err(command_error(&args, &output)),
        }
    }

    fn remotes(&self) -> Result<Vec<String>, GitError> {
        let stdout = run(&self.workdir, Access::Read, &["remote".into()], None)?;
        Ok(String::from_utf8_lossy(&stdout)
            .lines()
            .map(str::to_owned)
            .collect())
    }

    /// The unmerged files, as absolute paths.
    pub(crate) fn unmerged_paths(&self) -> Result<Vec<PathBuf>, GitError> {
        let args = [
            "diff",
            "--name-only",
            "--no-relative",
            "-z",
            "--diff-filter=U",
        ]
        .map(OsString::from);
        let stdout = run(&self.workdir, Access::Read, &args, None)?;
        stdout
            .split(|&byte| byte == 0)
            .filter(|name| !name.is_empty())
            .map(|name| {
                let path = gix::path::from_byte_slice(name).map_err(GitError::from_gix)?;
                Ok(self.workdir.join(path))
            })
            .collect()
    }

    /// Runs a git command that talks to `remote`, its prompts going to the
    /// askpass if there's one, else every prompt off.
    fn run_remote(&self, remote: &str, args: &[OsString]) -> Result<Output, RemoteError> {
        let own_ssh = ["GIT_SSH_COMMAND", "GIT_SSH"]
            .iter()
            .any(|var| std::env::var_os(var).is_some())
            || self.config("core.sshCommand")?.is_some();
        // Kept until git's exited, with the socket answering meanwhile. One
        // that can't be set up leaves the prompts off.
        #[cfg(unix)]
        let session = (self.askpass.as_ref())
            .and_then(|askpass| crate::askpass::Session::start(askpass, remote).ok());
        #[cfg(not(unix))]
        let _ = remote;
        // Git Credential Manager has its own switch, and would show its own
        // window otherwise.
        let mut envs: Vec<(&str, &Path)> = vec![
            ("GCM_INTERACTIVE", "never".as_ref()),
            ("GIT_EDITOR", "true".as_ref()),
        ];
        #[cfg(unix)]
        if let Some(session) = &session {
            envs.push(("GIT_ASKPASS", session.script()));
            if !own_ssh {
                // Asking even with a terminal to read from, which an app
                // started from one has.
                envs.push(("SSH_ASKPASS", session.script()));
                envs.push(("SSH_ASKPASS_REQUIRE", "force".as_ref()));
            }
            let mut with_config = session.config_args();
            with_config.extend_from_slice(args);
            let started = |group| session.started(group);
            let output = run_raw_with(
                &self.workdir,
                Access::Write,
                &with_config,
                None,
                &envs,
                Start::Group(&started),
            )?;
            if session.cancelled() {
                // Stopped, it may have said nothing of why.
                let text = combined(&output);
                let output = if text.is_empty() {
                    kiln_l10n::tr!("git-askpass-cancelled").to_string()
                } else {
                    text
                };
                return Err(RemoteError::Auth { output });
            }
            return Ok(output);
        }
        // An empty GIT_ASKPASS also keeps git from falling back to
        // SSH_ASKPASS for credentials.
        envs.push(("GIT_ASKPASS", "".as_ref()));
        if own_ssh {
            // A command of the user's own may not take ssh's options: an
            // inherited SSH_ASKPASS goes unused, and with no terminal (a
            // session of git's own) there's nothing else to prompt on.
            envs.push(("SSH_ASKPASS_REQUIRE", "never".as_ref()));
        } else {
            envs.push(("GIT_SSH_COMMAND", "ssh -o BatchMode=yes".as_ref()));
        }
        let output = run_raw_with(
            &self.workdir,
            Access::Write,
            args,
            None,
            &envs,
            Start::Session,
        )?;
        Ok(output)
    }
}

/// A config value with one, as git reads a boolean; `true` when git couldn't
/// read it.
fn parse_bool(value: &str) -> bool {
    match value.to_ascii_lowercase().as_str() {
        "" | "false" | "no" | "off" => false,
        "true" | "yes" | "on" => true,
        number => number.parse::<i64>() != Ok(0),
    }
}

/// Splits `line` into words as git's `split_cmdline` does: whitespace
/// separates, single quotes are literal, double quotes allow `\` escapes, and
/// `\` outside quotes escapes the next character. `None` for an unterminated
/// quote or a trailing `\`.
fn split_cmdline(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' | '\n' | '\r' => {
                if in_word {
                    words.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            '\'' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                in_word = true;
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => word.push(chars.next()?),
                        c => word.push(c),
                    }
                }
            }
            '\\' => {
                in_word = true;
                word.push(chars.next()?);
            }
            c => {
                in_word = true;
                word.push(c);
            }
        }
    }
    if in_word {
        words.push(word);
    }
    Some(words)
}

/// Whether `merge` signs after `tokens`, its options as `signs` says it does
/// before them. A token that is another option's argument, or follows `--`,
/// isn't an option. Abbreviations of `--gpg-sign` (from `--g`) and
/// `--no-gpg-sign` (from `--no-g`) count, and `-S` anywhere in a cluster of
/// short options signs.
fn merge_options_sign(tokens: &[String], mut signs: bool) -> bool {
    // Long options that take their argument as the next token.
    const WITH_ARG: [&str; 6] = [
        "message",
        "file",
        "strategy",
        "strategy-option",
        "cleanup",
        "into-name",
    ];
    let mut tokens = tokens.iter();
    while let Some(token) = tokens.next() {
        if token == "--" {
            break;
        }
        if let Some(long) = token.strip_prefix("--") {
            let (name, attached) = long
                .split_once('=')
                .map_or((long, false), |(name, _)| (name, true));
            if !name.is_empty() && "gpg-sign".starts_with(name) {
                signs = true;
            } else if name.len() >= 4 && "no-gpg-sign".starts_with(name) {
                signs = false;
            } else if !attached
                && !name.is_empty()
                && WITH_ARG.iter().any(|option| option.starts_with(name))
            {
                tokens.next();
            }
        } else if token.starts_with('-') {
            for (at, c) in token.char_indices().skip(1) {
                match c {
                    'S' => {
                        // The rest is the key id.
                        signs = true;
                        break;
                    }
                    'm' | 'F' | 's' | 'X' => {
                        // The rest, or else the next token, is the argument.
                        if at + 1 == token.len() {
                            tokens.next();
                        }
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
    signs
}

/// Trimmed stdout, `None` when that's empty.
fn non_empty(stdout: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

fn command_error(args: &[OsString], output: &Output) -> GitError {
    GitError::Command {
        args: args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect(),
        code: output.status.code(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned(),
    }
}

/// All git printed, stdout then stderr, trimmed.
fn combined(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    text.trim().to_owned()
}

/// `Ok` for a git that succeeded, else the error its output names.
fn outcome(output: Output) -> Result<(), RemoteError> {
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let output = combined(&output);
    Err(
        if stderr.contains("[rejected]") || stderr.contains("[remote rejected]") {
            RemoteError::Rejected { output }
        } else if AUTH_MARKERS.iter().any(|marker| stderr.contains(marker)) {
            RemoteError::Auth { output }
        } else {
            RemoteError::Failed { output }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signs(line: &str) -> bool {
        merge_options_sign(&split_cmdline(line).unwrap(), false)
    }

    #[test]
    fn option_arguments_and_after_double_dash_are_not_options() {
        assert!(signs("-S -m --no-gpg"));
        assert!(signs("-S -- --no-gpg"));
        assert!(signs("-S --message --no-gpg-sign"));
        assert!(signs("-S -vm --no-gpg-sign"));
        assert!(!signs("-S --no-gpg-sign"));
        assert!(!signs("-m -S"));
        assert!(!signs("-S -m x --no-gpg-sign"));
        assert!(signs("--no-gpg-sign --gpg-sign=k"));
        assert!(signs("-vSkey"));
    }

    #[test]
    fn only_git_whitespace_separates_words() {
        assert!(signs("--gpg-sign=key\u{a0}--no-gpg-sign"));
        assert_eq!(split_cmdline("a\u{a0}b").unwrap(), ["a\u{a0}b"]);
    }
}
