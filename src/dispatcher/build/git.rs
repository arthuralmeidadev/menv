//! Git plumbing used by the build pipeline.
//!
//! Everything here is read-only with respect to the developer's main checkout:
//! builds happen in separate worktrees, merges are computed in memory, and the
//! only repository mutation is appending to `.git/info/exclude`.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

use crate::dispatcher::build::util::{self, CapturedOutput};

/// Result of merging a branch into the base branch without checking out either.
pub enum MergeOutcome {
    /// Clean merge; `tree` is the resulting tree object id.
    Clean { tree: String },
    /// Conflicting merge; `files` lists the conflicted paths.
    Conflict { files: Vec<String> },
}

fn run_git(cwd: &Path, args: &[&str]) -> Result<CapturedOutput, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).current_dir(cwd);
    util::capture_command_output(cmd)
}

/// Run git and return trimmed stdout, turning a non-zero exit into an error.
fn capture_git_stdout(cwd: &Path, args: &[&str]) -> Result<String, String> {
    let output = run_git(cwd, args)?;
    if !output.status.success() {
        return Err(format!(
            "`git {}` failed ({}): {}",
            args.join(" "),
            output.status,
            output.stderr.trim()
        ));
    }

    Ok(output.stdout.trim_end_matches(['\r', '\n']).to_owned())
}

/// List local branch names.
///
/// `git branch` marks the current branch with `*`, branches checked out in
/// another worktree with `+`, and prints a `(HEAD detached ...)` line when
/// detached; none of those markers belong in a branch name.
pub fn list_branches(repo: &Path) -> Result<Vec<String>, String> {
    let stdout = capture_git_stdout(repo, &["branch"])?;

    Ok(stdout
        .lines()
        .map(|line| line.trim_start_matches(['*', '+']).trim())
        .filter(|line| !line.is_empty() && !line.starts_with('('))
        .map(ToOwned::to_owned)
        .collect())
}

/// Verify that `repo` is a git worktree root, including linked worktrees and
/// submodules where `.git` is a pointer file rather than a directory.
pub fn verify_repository(repo: &Path) -> Result<(), String> {
    let error = || {
        format!(
            "no git directory was found at '{}'",
            repo.join(".git").display()
        )
    };

    if !repo.join(".git").exists() {
        return Err(error());
    }

    let output = run_git(repo, &["rev-parse", "--absolute-git-dir"])?;
    if !output.status.success() || output.stdout.trim().is_empty() {
        return Err(error());
    }

    Ok(())
}

/// Resolve a branch, tag or revision to a commit SHA.
pub fn resolve_commit(repo: &Path, rev: &str) -> Result<String, String> {
    // `^{commit}` peels annotated tags to their commit; `--end-of-options`
    // keeps a revision that starts with `-` from being read as a flag.
    capture_git_stdout(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ],
    )
}

/// Read a commit's committer date as printed by `git show`.
///
/// The result is used as the author/committer date for generated merge commits
/// so those commits stay deterministic across runs.
pub fn read_commit_date(repo: &Path, rev: &str) -> Result<String, String> {
    capture_git_stdout(repo, &["show", "-s", "--format=%ci", rev])
}

/// Ensure a detached worktree exists at `worktree`, checked out at `rev`.
///
/// Worktrees are intentionally kept between builds so installed dependencies
/// and bundler caches survive. When the worktree already exists it is reset to
/// the target commit; untracked files are cleaned but `node_modules` and the
/// dependency marker are preserved. If the worktree is missing or broken (for
/// example after a partial cache delete), it is removed, pruned from git's
/// registry and recreated detached so it never claims a branch name.
pub fn ensure_worktree(repo: &Path, worktree: &Path, rev: &str) -> Result<(), String> {
    let worktree_path = worktree
        .to_str()
        .ok_or_else(|| format!("worktree path is not valid UTF-8: {}", worktree.display()))?;

    if worktree.join(".git").exists() {
        let output = run_git(worktree, &["reset", "--hard", rev])?;
        if output.status.success() {
            let _ = run_git(
                worktree,
                &[
                    "clean",
                    "-fd",
                    "-e",
                    "node_modules",
                    "-e",
                    ".menv-deps-hash",
                ],
            );
            return Ok(());
        }
    }

    let _ = run_git(repo, &["worktree", "remove", "--force", worktree_path]);
    util::remove_directory_if_exists(worktree)?;
    let _ = run_git(repo, &["worktree", "prune"]);

    if let Some(parent) = worktree.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create '{}': {err}", parent.display()))?;
    }

    capture_git_stdout(repo, &["worktree", "add", "--detach", worktree_path, rev]).map(|_| ())
}

/// Merge `branch` into `base` in memory without touching any worktree.
///
/// Uses `git merge-tree --write-tree --name-only` (requires git >= 2.38).
/// Exit code 0 is a clean merge, 1 is a conflict and anything else is an error.
/// In the conflict case the first stdout line is the tree OID and the following
/// non-empty lines are the conflicted paths, up to the informational messages.
pub fn compute_merge_tree(repo: &Path, base: &str, branch: &str) -> Result<MergeOutcome, String> {
    let output = run_git(
        repo,
        &["merge-tree", "--write-tree", "--name-only", base, branch],
    )?;

    match output.status.code() {
        Some(0) | Some(1) => {}
        _ => {
            return Err(format!(
                "`git merge-tree` failed ({}): {}",
                output.status,
                output.stderr.trim()
            ));
        }
    }

    let mut lines = output.stdout.lines();
    let tree = lines.next().unwrap_or_default().trim().to_owned();
    if tree.is_empty() {
        return Err(format!(
            "`git merge-tree` returned no tree: {}",
            output.stdout.trim()
        ));
    }

    if output.status.success() {
        return Ok(MergeOutcome::Clean { tree });
    }

    let conflicted_files = lines
        .take_while(|line| !line.trim().is_empty())
        .map(|line| line.trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect();

    Ok(MergeOutcome::Conflict {
        files: conflicted_files,
    })
}

/// Create a commit object from a tree without updating any branch.
///
/// The author and committer are pinned to `menv` so this works on machines
/// without git identity configured. The caller supplies the base commit's date
/// so identical inputs produce the same commit SHA, which lets the incremental
/// build check skip an unchanged merged build.
pub fn create_commit_from_tree(
    repo: &Path,
    tree: &str,
    parents: &[&str],
    message: &str,
    date: &str,
) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo)
        .arg("-c")
        .arg("user.name=menv")
        .arg("-c")
        .arg("user.email=menv@local")
        .arg("commit-tree")
        .arg(tree);

    for parent in parents {
        cmd.arg("-p").arg(parent);
    }

    cmd.arg("-m")
        .arg(message)
        .env("GIT_AUTHOR_DATE", date)
        .env("GIT_COMMITTER_DATE", date)
        // Inherited identity variables outrank `-c user.name`/`user.email`.
        // Pin every identity field explicitly so the synthetic commit SHA is
        // reproducible regardless of the caller's git environment.
        .env("GIT_AUTHOR_NAME", "menv")
        .env("GIT_AUTHOR_EMAIL", "menv@local")
        .env("GIT_COMMITTER_NAME", "menv")
        .env("GIT_COMMITTER_EMAIL", "menv@local");

    let output = util::capture_command_output(cmd)?;
    if !output.status.success() {
        return Err(format!(
            "`git commit-tree` failed ({}): {}",
            output.status,
            output.stderr.trim()
        ));
    }

    Ok(output.stdout.trim().to_owned())
}

/// Resolve the shared git directory (common to the main checkout and worktrees).
pub fn resolve_git_common_dir(repo: &Path) -> Result<PathBuf, String> {
    let raw = capture_git_stdout(repo, &["rev-parse", "--git-common-dir"])?;
    let path = PathBuf::from(raw);

    Ok(if path.is_absolute() {
        path
    } else {
        repo.join(path)
    })
}

/// Check whether a repo-relative path is ignored by `.gitignore`, excludes, etc.
pub fn is_path_ignored(repo: &Path, path: &str) -> bool {
    matches!(run_git(repo, &["check-ignore", "-q", "--", path]), Ok(output) if output.status.success())
}

/// Remove every registered worktree whose directory lives under `worktrees_dir`.
///
/// `git worktree remove --force --force` is attempted first so git's registry
/// stays consistent (including worktrees containing `node_modules` or marked
/// locked). The caller removes the cache directory afterwards for anything git
/// declined to remove, and `git worktree prune` clears stale registry entries.
/// Returns the number of registered worktrees matched.
pub fn remove_worktrees_under(repo: &Path, worktrees_dir: &Path) -> Result<usize, String> {
    let stdout = capture_git_stdout(repo, &["worktree", "list", "--porcelain"])?;
    let canonical_base =
        fs::canonicalize(worktrees_dir).unwrap_or_else(|_| worktrees_dir.to_path_buf());
    let mut matched = 0;

    for path in stdout
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
    {
        let worktree = PathBuf::from(path);
        let canonical = fs::canonicalize(&worktree).unwrap_or_else(|_| worktree.clone());

        if !canonical.starts_with(&canonical_base) {
            continue;
        }

        let _ = run_git(repo, &["worktree", "remove", "--force", "--force", path]);
        matched += 1;
    }

    let _ = run_git(repo, &["worktree", "prune"]);
    Ok(matched)
}

/// Append `entry` to `.git/info/exclude` when it is not already present.
///
/// Using the repository-local exclude file keeps generated output out of
/// `git status` without modifying the tracked `.gitignore`. The file lives in
/// the common git directory, so the entry also applies inside worktrees.
/// Returns `true` when an entry was actually added.
pub fn add_to_exclude(repo: &Path, entry: &str) -> Result<bool, String> {
    let exclude_path = resolve_git_common_dir(repo)?.join("info").join("exclude");

    if let Some(parent) = exclude_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create '{}': {err}", parent.display()))?;
    }

    let existing = fs::read_to_string(&exclude_path).unwrap_or_default();
    if existing.lines().any(|line| line.trim() == entry) {
        return Ok(false);
    }

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&exclude_path)
        .map_err(|err| format!("failed to open '{}': {err}", exclude_path.display()))?;

    if !existing.is_empty() && !existing.ends_with('\n') {
        writeln!(file)
            .map_err(|err| format!("failed to write '{}': {err}", exclude_path.display()))?;
    }
    writeln!(file, "{entry}")
        .map_err(|err| format!("failed to write '{}': {err}", exclude_path.display()))?;

    Ok(true)
}
