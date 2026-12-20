//! `menv clean` removes generated output and cached build state.
//!
//! Cleanup is deliberately conservative: it refuses to delete the repository
//! itself, a directory containing another git repository, or a cache path that
//! does not look like menv's own per-repository cache.

use std::{fs, path::Path, process::exit};

use crate::{
    cli::CleanArgs,
    dispatcher::build::{git, util},
};

pub fn clean(args: CleanArgs) {
    if let Err(error) = run_clean(args) {
        eprintln!("Error: {error}");
        exit(1);
    }
}

fn run_clean(args: CleanArgs) -> Result<(), String> {
    let repo_dir = args.input_dir;
    let git_dir = repo_dir.join(".git");
    if !git_dir.is_dir() {
        return Err(format!(
            "no git directory was found at '{}'",
            git_dir.display()
        ));
    }

    let output_dir = util::resolve_against_repo(&repo_dir, &args.output_dir);
    let cache_dir = util::resolve_repo_cache_dir(&repo_dir);

    if !looks_like_menv_cache(&cache_dir) {
        return Err(format!(
            "refusing to remove unexpected cache path '{}'",
            cache_dir.display()
        ));
    }
    validate_removable_output(&repo_dir, &output_dir)?;

    let output_exists = output_dir.exists();
    let cache_exists = cache_dir.exists();

    if !output_exists && !cache_exists {
        println!("Nothing to clean.");
        return Ok(());
    }

    if args.dry_run {
        if output_exists {
            println!("Would remove output directory '{}'.", output_dir.display());
        }
        if cache_exists {
            println!("Would remove cache directory '{}'.", cache_dir.display());
        }
        return Ok(());
    }

    if output_exists {
        util::remove_directory_if_exists(&output_dir)?;
        println!("Removed output directory '{}'.", output_dir.display());
    }

    if cache_exists {
        let worktrees_dir = cache_dir.join("worktrees");

        // Unregister worktrees before deleting their directories so git does
        // not keep stale entries in `git worktree list`.
        if let Err(error) = git::remove_worktrees_under(&repo_dir, &worktrees_dir) {
            eprintln!("Warning: could not unregister git worktrees: {error}");
        }

        util::remove_directory_if_exists(&cache_dir)?;
        println!("Removed cache directory '{}'.", cache_dir.display());
    }

    Ok(())
}

/// Refuse cleanup targets that would destroy the repository or another repo.
fn validate_removable_output(repo_dir: &Path, output_dir: &Path) -> Result<(), String> {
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
            "refusing to remove '{}' because it is or contains the repository",
            output_dir.display()
        ));
    }

    if canonical_output.join(".git").exists() {
        return Err(format!(
            "refusing to remove '{}' because it looks like a git repository",
            output_dir.display()
        ));
    }

    Ok(())
}

fn looks_like_menv_cache(cache_dir: &Path) -> bool {
    cache_dir.file_name().is_some()
        && cache_dir
            .parent()
            .and_then(|parent| parent.file_name())
            .map(|name| name == std::ffi::OsStr::new("menv"))
            .unwrap_or(false)
}
