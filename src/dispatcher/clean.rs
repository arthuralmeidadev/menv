//! `menv clean` removes generated output and cached build state.
//!
//! Cleanup is deliberately conservative: it refuses to delete the repository
//! itself, a directory containing another git repository, or a cache path that
//! does not look like menv's own per-repository cache.

use std::{path::Path, process::exit};

use crate::{
    cli::CleanArgs,
    dispatcher::build::{git, util},
    ui::Ui,
};

pub fn clean(args: CleanArgs) {
    if let Err(error) = run_clean(args) {
        eprintln!("Error: {error}");
        exit(1);
    }
}

fn run_clean(args: CleanArgs) -> Result<(), String> {
    println!(
        "menv {} - clean output and cache",
        env!("CARGO_PKG_VERSION")
    );
    let repo_dir = args.input_dir;
    git::verify_repository(&repo_dir)?;

    let output_dir = util::resolve_against_repo(&repo_dir, &args.output_dir);
    let cache_dir = util::resolve_repo_cache_dir(&repo_dir);

    if !looks_like_menv_cache(&cache_dir) {
        return Err(format!(
            "refusing to remove unexpected cache path '{}'",
            cache_dir.display()
        ));
    }
    util::validate_output_directory(&repo_dir, &output_dir, "remove")?;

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
        println!("Dry run complete; nothing was removed.");
        return Ok(());
    }

    let ui = Ui::spinner();

    if output_exists {
        ui.set_message(format!(
            "Removing output directory '{}'...",
            output_dir.display()
        ));
        util::remove_directory_if_exists(&output_dir)?;
        ui.println(format!(
            "Removed output directory '{}'.",
            output_dir.display()
        ));
    }

    if cache_exists {
        let worktrees_dir = cache_dir.join("worktrees");

        // Unregister worktrees before deleting their directories so git does
        // not keep stale entries in `git worktree list`.
        ui.set_message(format!(
            "Unregistering git worktrees under '{}'...",
            worktrees_dir.display()
        ));
        if let Err(error) = git::remove_worktrees_under(&repo_dir, &worktrees_dir) {
            ui.eprintln(format!(
                "Warning: could not unregister git worktrees: {error}"
            ));
        }

        ui.set_message(format!(
            "Removing cache directory '{}'...",
            cache_dir.display()
        ));
        util::remove_directory_if_exists(&cache_dir)?;
        ui.println(format!(
            "Removed cache directory '{}'.",
            cache_dir.display()
        ));
    }

    ui.finish_and_clear();
    drop(ui);

    println!("Clean complete.");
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
