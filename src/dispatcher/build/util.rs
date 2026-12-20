//! OS and hashing helpers used by the build pipeline.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    time::{SystemTime, UNIX_EPOCH},
};

use sha2::{Digest, Sha256};

/// Output captured from a short-lived command (used for git plumbing calls).
pub struct CapturedOutput {
    pub status: ExitStatus,
    pub stdout: String,
    pub stderr: String,
}

/// Run a command and capture its output, decoding non-UTF-8 bytes lossily.
pub fn capture_command_output(mut cmd: Command) -> Result<CapturedOutput, String> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    let output = cmd
        .output()
        .map_err(|err| format!("failed to run '{program}': {err}"))?;

    Ok(CapturedOutput {
        status: output.status,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    })
}

/// Run a shell command with inherited stdio so install and build progress is
/// visible in real time.
///
/// Commands are executed through `cmd /C` on Windows and `sh -c` elsewhere.
pub fn run_shell_inherited(
    command: &str,
    cwd: &Path,
    envs: &[(&str, &str)],
) -> Result<ExitStatus, String> {
    let mut cmd = create_shell_command(command, cwd);
    for (key, value) in envs {
        cmd.env(key, value);
    }

    cmd.status()
        .map_err(|err| format!("failed to run '{command}': {err}"))
}

#[cfg(windows)]
fn create_shell_command(command: &str, cwd: &Path) -> Command {
    let mut cmd = Command::new("cmd");
    cmd.arg("/C").arg(command);
    cmd.current_dir(cwd);
    cmd
}

#[cfg(not(windows))]
fn create_shell_command(command: &str, cwd: &Path) -> Command {
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(command);
    cmd.current_dir(cwd);
    cmd
}

/// Turn a git branch name into a safe directory/URL identifier.
///
/// Slashes become `__` (so `feature/login` keeps a recognizable name) and any
/// remaining character outside `[A-Za-z0-9_-]` becomes `_`.
pub fn sanitize_branch_name(name: &str) -> String {
    name.replace('/', "__")
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                return ch;
            }

            '_'
        })
        .collect()
}

fn encode_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;

    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Hash arbitrary byte slices into a SHA-256 hex digest.
///
/// Each part is length-prefixed so `["ab", "c"]` and `["a", "bc"]` produce
/// different hashes.
pub fn compute_sha256_hex(parts: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_le_bytes());
        hasher.update(part);
    }
    encode_hex(&hasher.finalize())
}

/// Hash the dependency manifests and lockfiles present in a worktree.
///
/// Used as the cache key for skipping dependency installs and for knowing
/// whether an artifact is still valid after a checkout.
pub fn hash_dependencies(worktree: &Path) -> String {
    const DEPENDENCY_FILES: &[&str] = &[
        "package.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "bun.lock",
        "bun.lockb",
    ];

    let mut hasher = Sha256::new();
    for file_name in DEPENDENCY_FILES {
        let path = worktree.join(file_name);
        // Missing files are simply not part of the dependency fingerprint.
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        hasher.update(file_name.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(&bytes);
    }
    encode_hex(&hasher.finalize())
}

/// Hash the effective install command together with the dependency files.
///
/// The marker written in the worktree uses this value instead of the raw
/// dependency hash so changing `install_script` (or the auto-detected command)
/// forces dependencies to be installed again.
pub fn compute_install_marker(deps_hash: &str, install_script: Option<&str>) -> String {
    compute_sha256_hex(&[
        deps_hash.as_bytes(),
        install_script.unwrap_or("<none>").as_bytes(),
    ])
}

/// Refuse output locations that would write into or delete the repository
/// itself, a parent containing it, or another git repository.
pub fn validate_output_directory(
    repo_dir: &Path,
    output_dir: &Path,
    action: &str,
) -> Result<(), String> {
    if !output_dir.exists() {
        return Ok(());
    }

    let canonical_repo = fs::canonicalize(repo_dir)
        .map_err(|err| format!("failed to resolve '{}': {err}", repo_dir.display()))?;
    let canonical_output = fs::canonicalize(output_dir)
        .map_err(|err| format!("failed to resolve '{}': {err}", output_dir.display()))?;

    // This catches the repository root itself and any parent directory (such as
    // `..` or a filesystem root) that contains the repository.
    if canonical_output == canonical_repo || canonical_repo.starts_with(&canonical_output) {
        return Err(format!(
            "refusing to {action} '{}' because it is or contains the repository",
            output_dir.display()
        ));
    }

    if canonical_output.join(".git").exists() {
        return Err(format!(
            "refusing to {action} '{}' because it looks like a git repository",
            output_dir.display()
        ));
    }

    Ok(())
}

/// Resolve a CLI path against the repository directory unless it is absolute.
pub fn resolve_against_repo(repo_dir: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        repo_dir.join(path)
    }
}

/// Return the per-repository cache directory used for persistent worktrees.
///
/// The key is derived from the canonical repository path so different checkouts
/// (or worktrees) of different repositories never share state.
pub fn resolve_repo_cache_dir(repo: &Path) -> PathBuf {
    let base = env::var_os("MENV_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(resolve_cache_base);
    let canonical = fs::canonicalize(repo).unwrap_or_else(|_| repo.to_path_buf());
    let key = &compute_sha256_hex(&[canonical.to_string_lossy().as_bytes()])[..16];
    base.join("menv").join(key)
}

fn resolve_cache_base() -> PathBuf {
    #[cfg(windows)]
    if let Some(path) = env::var_os("LOCALAPPDATA") {
        return PathBuf::from(path);
    }

    if let Some(path) = env::var_os("XDG_CACHE_HOME") {
        return PathBuf::from(path);
    }
    if let Some(path) = env::var_os("HOME") {
        return PathBuf::from(path).join(".cache");
    }
    env::temp_dir()
}

/// Current time as seconds since the Unix epoch, stored in metadata/manifest.
pub fn get_unix_timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

/// Remove a directory if it exists; a missing directory is treated as success.
pub fn remove_directory_if_exists(path: &Path) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!(
            "failed to remove directory '{}': {err}",
            path.display()
        )),
    }
}

/// Recursively copy `source` into `destination`, creating directories as needed.
pub fn copy_directory_recursive(source: &Path, destination: &Path) -> Result<(), String> {
    fs::create_dir_all(destination).map_err(|err| {
        format!(
            "failed to create directory '{}': {err}",
            destination.display()
        )
    })?;

    let entries = fs::read_dir(source)
        .map_err(|err| format!("failed to read directory '{}': {err}", source.display()))?;

    for entry in entries {
        let entry = entry
            .map_err(|err| format!("failed to read entry in '{}': {err}", source.display()))?;
        let from = entry.path();
        let to = destination.join(entry.file_name());

        let metadata = fs::metadata(&from)
            .map_err(|err| format!("failed to inspect '{}': {err}", from.display()))?;

        if metadata.is_dir() {
            copy_directory_recursive(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|err| {
                format!(
                    "failed to copy '{}' to '{}': {err}",
                    from.display(),
                    to.display()
                )
            })?;
        }
    }

    Ok(())
}
