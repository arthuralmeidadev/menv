//! `menv build` pipeline.
//!
//! For every configured branch, and for both modes (the branch as-is and the
//! branch merged into the base branch), this module:
//!
//! 1. checks out the target commit in a persistent detached git worktree,
//! 2. installs dependencies only when package/lock files changed,
//! 3. runs the build script inside that worktree,
//! 4. copies the resulting `dist_dir` into `menv_dist/branches/<id>/<mode>`,
//! 5. stores per-mode metadata and a root `manifest.json` for the boot screen,
//! 6. writes the static boot screen (`index.html`) into the output root.
//!
//! The developer's real checkout and its `dist/` are never modified.

pub mod config;
pub mod git;
pub mod manifest;
pub mod shell;
pub mod util;

use std::{collections::BTreeMap, fs, path::Path, process::exit};

use crate::{
    cli::BuildArgs,
    dispatcher::build::{
        config::{Config, GitBranch},
        git::MergeOutcome,
        manifest::{BuildMeta, EntryKind, Manifest, ManifestBranch, ManifestMode, ModeStatus},
    },
};

const ISOLATED_MODE: &str = "isolated";
const MERGED_MODE: &str = "merged";

const DEFAULT_BUILD_SCRIPT: &str = "npm run build";
const DEFAULT_BASE_BRANCH: &str = "test";
const DEFAULT_ENV_MODE: &str = "test";
const DEFAULT_DIST_DIR: &str = "dist";
const DEFAULT_ENTRY: &str = "index.js";
const DEFAULT_ROOT_SELECTOR: &str = "#root";

struct BuildContext<'a> {
    repo_dir: &'a Path,
    output_dir: &'a Path,
    worktrees_dir: &'a Path,
    config: &'a Config,
    base_branch: &'a str,
    env_mode: &'a str,
}

pub fn build(args: BuildArgs) {
    if let Err(error) = run_build(args) {
        eprintln!("Error: {error}");
        exit(1);
    }
}

fn run_build(args: BuildArgs) -> Result<(), String> {
    let repo_dir = args.input_dir;
    let git_dir = repo_dir.join(".git");
    if !git_dir.is_dir() {
        return Err(format!(
            "no git directory was found at '{}'",
            git_dir.display()
        ));
    }

    let config = Config::read_from_path(&args.config)?;
    let output_dir = util::resolve_against_repo(&repo_dir, &args.output_dir);

    fs::create_dir_all(&output_dir)
        .map_err(|err| format!("failed to create '{}': {err}", output_dir.display()))?;
    ignore_output_directory(&repo_dir, &output_dir)?;

    let local_branches = git::list_branches(&repo_dir)?;

    let base_branch = config
        .base_branch
        .clone()
        .unwrap_or_else(|| DEFAULT_BASE_BRANCH.to_owned());
    let base_commit = if local_branches.iter().any(|name| name == &base_branch) {
        Some(git::resolve_commit(&repo_dir, &base_branch)?)
    } else {
        eprintln!("Warning: base branch '{base_branch}' was not found; merged mode is disabled.");
        None
    };

    let env_mode = config
        .env_mode
        .clone()
        .unwrap_or_else(|| DEFAULT_ENV_MODE.to_owned());
    let root_selector = config
        .root_selector
        .clone()
        .unwrap_or_else(|| DEFAULT_ROOT_SELECTOR.to_owned());

    // Worktrees live in the OS cache directory, keyed per repository, so they
    // never show up inside the repo and can be removed independently.
    let worktrees_dir = util::resolve_repo_cache_dir(&repo_dir).join("worktrees");
    fs::create_dir_all(&worktrees_dir)
        .map_err(|err| format!("failed to create '{}': {err}", worktrees_dir.display()))?;

    let mut manifest_branches = Vec::new();
    let mut any_build_failed = false;

    {
        let ctx = BuildContext {
            repo_dir: &repo_dir,
            output_dir: &output_dir,
            worktrees_dir: &worktrees_dir,
            config: &config,
            base_branch: &base_branch,
            env_mode: &env_mode,
        };

        for branch in &config.git_branches {
            if !local_branches.iter().any(|name| name == &branch.name) {
                eprintln!(
                    "Warning: configured branch '{}' was not found in git branches.",
                    branch.name
                );
                continue;
            }

            let branch_commit = match git::resolve_commit(&repo_dir, &branch.name) {
                Ok(sha) => sha,
                Err(error) => {
                    eprintln!(
                        "Warning: could not resolve branch '{}': {error}",
                        branch.name
                    );
                    continue;
                }
            };

            println!(
                "Building '{}' ({})",
                branch.name,
                shorten_sha(&branch_commit)
            );

            let branch_id = util::sanitize_branch_name(&branch.name);
            let mut modes = BTreeMap::new();

            let isolated_meta = build_mode(&ctx, branch, ISOLATED_MODE, &branch_commit, None);
            any_build_failed |= isolated_meta.status == ModeStatus::Failed;
            modes.insert(
                isolated_meta.mode.clone(),
                map_to_manifest_mode(&branch_id, &isolated_meta),
            );

            if let Some(base_commit) = base_commit.as_deref() {
                let merged_meta = build_merged_mode(&ctx, branch, &branch_commit, base_commit);
                any_build_failed |= merged_meta.status == ModeStatus::Failed;
                modes.insert(
                    merged_meta.mode.clone(),
                    map_to_manifest_mode(&branch_id, &merged_meta),
                );
            }

            manifest_branches.push(ManifestBranch {
                id: branch_id,
                name: branch.name.clone(),
                alias: branch.alias.clone(),
                modes,
            });
        }
    }

    let manifest = Manifest {
        generated_at: util::get_unix_timestamp(),
        base_branch: Some(base_branch),
        base_sha: base_commit,
        menv_version: env!("CARGO_PKG_VERSION").to_owned(),
        root_selector,
        branches: manifest_branches,
    };

    manifest::write_json_file(&output_dir.join("manifest.json"), &manifest)?;
    shell::write_boot_screen(&output_dir)?;

    println!(
        "Wrote {} branch build(s) to '{}'.",
        manifest.branches.len(),
        output_dir.display()
    );

    if any_build_failed {
        return Err("one or more branch builds failed".to_owned());
    }

    Ok(())
}

/// Build the merged variant of a branch: the branch merged onto the base branch.
///
/// The merge is computed in memory with `git merge-tree`, then turned into a
/// synthetic commit with `git commit-tree`. Conflicting branches are recorded
/// as `conflict` metadata rather than treated as build errors.
fn build_merged_mode(
    ctx: &BuildContext,
    branch: &GitBranch,
    branch_commit: &str,
    base_commit: &str,
) -> BuildMeta {
    match git::compute_merge_tree(ctx.repo_dir, ctx.base_branch, &branch.name) {
        Ok(MergeOutcome::Clean { tree }) => {
            // Using a stable date makes the generated commit SHA reproducible:
            // while branch and base commits stay unchanged, the same commit is
            // produced and the incremental check can skip rebuilding.
            let commit_date = git::read_commit_date(ctx.repo_dir, ctx.base_branch)
                .unwrap_or_else(|_| "0 +0000".to_owned());
            let message = format!("menv: merge '{}' onto '{}'", branch.name, ctx.base_branch);

            match git::create_commit_from_tree(
                ctx.repo_dir,
                &tree,
                &[base_commit, branch_commit],
                &message,
                &commit_date,
            ) {
                Ok(merge_commit) => {
                    build_mode(ctx, branch, MERGED_MODE, &merge_commit, Some(base_commit))
                }
                Err(error) => record_failed_mode(
                    ctx,
                    branch,
                    MERGED_MODE,
                    branch_commit,
                    Some(base_commit),
                    error,
                ),
            }
        }
        Ok(MergeOutcome::Conflict { files }) => {
            record_conflicting_mode(ctx, branch, branch_commit, base_commit, files)
        }
        Err(error) => record_failed_mode(
            ctx,
            branch,
            MERGED_MODE,
            branch_commit,
            Some(base_commit),
            error,
        ),
    }
}

/// Build one mode of one branch and always return metadata describing the outcome.
///
/// Per-branch failures are captured into `failed` metadata so the rest of the
/// configured branches still build.
fn build_mode(
    ctx: &BuildContext,
    branch: &GitBranch,
    mode: &str,
    target_commit: &str,
    base_commit: Option<&str>,
) -> BuildMeta {
    let branch_id = util::sanitize_branch_name(&branch.name);
    let mode_output_dir = ctx.output_dir.join("branches").join(&branch_id).join(mode);

    match attempt_mode_build(
        ctx,
        branch,
        mode,
        target_commit,
        base_commit,
        &branch_id,
        &mode_output_dir,
    ) {
        Ok(meta) => meta,
        Err(error) => {
            eprintln!("  [{mode}] failed: {error}");
            record_failed_mode(ctx, branch, mode, target_commit, base_commit, error)
        }
    }
}

/// Perform the actual worktree checkout, dependency install, build and artifact
/// collection for one mode, returning the resulting metadata on success.
fn attempt_mode_build(
    ctx: &BuildContext,
    branch: &GitBranch,
    mode: &str,
    target_commit: &str,
    base_commit: Option<&str>,
    branch_id: &str,
    mode_output_dir: &Path,
) -> Result<BuildMeta, String> {
    let worktree = ctx.worktrees_dir.join(format!("{branch_id}-{mode}"));
    git::ensure_worktree(ctx.repo_dir, &worktree, target_commit)?;

    let deps_hash = util::hash_dependencies(&worktree);
    let build_hash = compute_build_hash(ctx, branch, mode);

    // Skip the build when the previous artifact still matches every input that
    // affects it. `base_commit` is compared as well so a new base branch commit
    // rebuilds merged mode even though the branch itself did not change.
    if let Some(existing_meta) = manifest::read_build_meta(&mode_output_dir.join(".meta.json")) {
        let entry_still_exists = existing_meta
            .entry
            .as_deref()
            .map(|entry| mode_output_dir.join(entry).is_file())
            .unwrap_or(false);

        let is_up_to_date = existing_meta.status == ModeStatus::Ok
            && existing_meta.sha.as_deref() == Some(target_commit)
            && existing_meta.base_sha.as_deref() == base_commit
            && existing_meta.deps_hash.as_deref() == Some(deps_hash.as_str())
            && existing_meta.build_hash == build_hash
            && entry_still_exists;

        if is_up_to_date {
            println!("  [{mode}] up to date");
            return Ok(existing_meta);
        }
    }

    let install_script = match ctx.config.install_script.clone() {
        Some(script) => Some(script),
        None => detect_install_script(&worktree),
    };

    let deps_marker_path = worktree.join(".menv-deps-hash");
    let installed_deps_hash = fs::read_to_string(&deps_marker_path).ok();
    if installed_deps_hash.as_deref().map(str::trim) != Some(deps_hash.as_str()) {
        if let Some(script) = &install_script {
            println!("  [{mode}] installing dependencies: {script}");
            let status = util::run_shell_inherited(script, &worktree, &[])?;
            if !status.success() {
                return Err(format!("install script failed ({status})"));
            }
        }

        fs::write(&deps_marker_path, &deps_hash)
            .map_err(|err| format!("failed to write '{}': {err}", deps_marker_path.display()))?;
    }

    // Remove any build output left in the worktree by a previous run so stale
    // files cannot end up in the collected artifact.
    let dist_dir_name = ctx.config.dist_dir.as_deref().unwrap_or(DEFAULT_DIST_DIR);
    let worktree_dist_dir = worktree.join(dist_dir_name);
    util::remove_directory_if_exists(&worktree_dist_dir)?;

    let configured_script = branch
        .build_script
        .as_deref()
        .or(ctx.config.build_script.as_deref())
        .unwrap_or(DEFAULT_BUILD_SCRIPT);
    let build_script =
        render_build_script(configured_script, ctx.env_mode, &branch.name, target_commit);

    println!("  [{mode}] building: {build_script}");
    let envs = [
        ("MENV_BRANCH", branch.name.as_str()),
        ("MENV_MODE", mode),
        ("MENV_SHA", target_commit),
        ("MENV_ENV_MODE", ctx.env_mode),
    ];
    let status = util::run_shell_inherited(&build_script, &worktree, &envs)?;
    if !status.success() {
        return Err(format!("build script failed ({status})"));
    }

    if !worktree_dist_dir.is_dir() {
        return Err(format!(
            "build finished but '{}' was not produced",
            worktree_dist_dir.display()
        ));
    }

    util::remove_directory_if_exists(mode_output_dir)?;
    fs::create_dir_all(mode_output_dir)
        .map_err(|err| format!("failed to create '{}': {err}", mode_output_dir.display()))?;
    util::copy_directory_recursive(&worktree_dist_dir, mode_output_dir)?;

    let configured_entry = ctx.config.entry.as_deref().unwrap_or(DEFAULT_ENTRY);
    let (kind, entry) = detect_entry(mode_output_dir, configured_entry)?;

    let meta = BuildMeta {
        id: branch_id.to_owned(),
        branch: branch.name.clone(),
        alias: branch.alias.clone(),
        mode: mode.to_owned(),
        kind: Some(kind),
        sha: Some(target_commit.to_owned()),
        base_sha: base_commit.map(ToOwned::to_owned),
        deps_hash: Some(deps_hash),
        build_hash,
        status: ModeStatus::Ok,
        entry: Some(entry),
        built_at: util::get_unix_timestamp(),
        error: None,
        conflict_files: Vec::new(),
    };

    manifest::write_json_file(&mode_output_dir.join(".meta.json"), &meta)?;
    Ok(meta)
}

fn record_failed_mode(
    ctx: &BuildContext,
    branch: &GitBranch,
    mode: &str,
    target_commit: &str,
    base_commit: Option<&str>,
    error: String,
) -> BuildMeta {
    let meta = BuildMeta {
        id: util::sanitize_branch_name(&branch.name),
        branch: branch.name.clone(),
        alias: branch.alias.clone(),
        mode: mode.to_owned(),
        kind: None,
        sha: Some(target_commit.to_owned()),
        base_sha: base_commit.map(ToOwned::to_owned),
        deps_hash: None,
        build_hash: compute_build_hash(ctx, branch, mode),
        status: ModeStatus::Failed,
        entry: None,
        built_at: util::get_unix_timestamp(),
        error: Some(error),
        conflict_files: Vec::new(),
    };

    store_mode_metadata(ctx, &meta);
    meta
}

fn record_conflicting_mode(
    ctx: &BuildContext,
    branch: &GitBranch,
    branch_commit: &str,
    base_commit: &str,
    conflict_files: Vec<String>,
) -> BuildMeta {
    println!(
        "  [{}] conflict: {} file(s) do not merge cleanly",
        MERGED_MODE,
        conflict_files.len()
    );

    let meta = BuildMeta {
        id: util::sanitize_branch_name(&branch.name),
        branch: branch.name.clone(),
        alias: branch.alias.clone(),
        mode: MERGED_MODE.to_owned(),
        kind: None,
        sha: Some(branch_commit.to_owned()),
        base_sha: Some(base_commit.to_owned()),
        deps_hash: None,
        build_hash: compute_build_hash(ctx, branch, MERGED_MODE),
        status: ModeStatus::Conflict,
        entry: None,
        built_at: util::get_unix_timestamp(),
        error: Some("branch does not merge cleanly into the base branch".to_owned()),
        conflict_files,
    };

    store_mode_metadata(ctx, &meta);
    meta
}

/// Write metadata for a mode, removing any previous artifacts first.
///
/// This guarantees a failed or conflicting rebuild never leaves an older
/// successful artifact behind with stale metadata pointing at it.
fn store_mode_metadata(ctx: &BuildContext, meta: &BuildMeta) {
    let mode_output_dir = ctx
        .output_dir
        .join("branches")
        .join(&meta.id)
        .join(&meta.mode);

    let _ = util::remove_directory_if_exists(&mode_output_dir);
    if fs::create_dir_all(&mode_output_dir).is_err() {
        return;
    }
    let _ = manifest::write_json_file(&mode_output_dir.join(".meta.json"), meta);
}

/// Hash the build settings that affect the artifact, for incremental skips.
fn compute_build_hash(ctx: &BuildContext, branch: &GitBranch, mode: &str) -> String {
    let build_script = branch
        .build_script
        .as_deref()
        .or(ctx.config.build_script.as_deref())
        .unwrap_or(DEFAULT_BUILD_SCRIPT);
    let install_script = ctx.config.install_script.as_deref().unwrap_or("");
    let dist_dir = ctx.config.dist_dir.as_deref().unwrap_or(DEFAULT_DIST_DIR);
    let entry = ctx.config.entry.as_deref().unwrap_or(DEFAULT_ENTRY);

    util::compute_sha256_hex(&[
        build_script.as_bytes(),
        install_script.as_bytes(),
        dist_dir.as_bytes(),
        entry.as_bytes(),
        ctx.env_mode.as_bytes(),
        mode.as_bytes(),
    ])
}

/// Substitute `{mode}`, `{branch}` and `{sha}` placeholders in a build script.
fn render_build_script(script: &str, env_mode: &str, branch: &str, sha: &str) -> String {
    script
        .replace("{mode}", env_mode)
        .replace("{branch}", branch)
        .replace("{sha}", sha)
}

/// Choose an install command from the lockfile found in the worktree.
///
/// Returns `None` when there is no `package.json`, in which case dependency
/// installation is skipped entirely.
fn detect_install_script(worktree: &Path) -> Option<String> {
    let has_file = |name: &str| worktree.join(name).is_file();

    if !has_file("package.json") {
        return None;
    }

    let script = if has_file("pnpm-lock.yaml") {
        "pnpm install --frozen-lockfile"
    } else if has_file("yarn.lock") {
        "yarn install --frozen-lockfile"
    } else if has_file("bun.lockb") || has_file("bun.lock") {
        "bun install --frozen-lockfile"
    } else if has_file("package-lock.json") {
        "npm ci"
    } else {
        "npm install"
    };

    Some(script.to_owned())
}

/// Locate the artifact entry inside a mode output directory and classify it.
///
/// A configured `entry` (default `index.js`) is treated as a single ES module
/// unless it ends in `.html`. When the configured entry is missing but a normal
/// bundler `index.html` exists, that file is used as an iframe entry and a
/// warning is printed because the project likely needs a single-file build.
fn detect_entry(
    mode_output_dir: &Path,
    configured_entry: &str,
) -> Result<(EntryKind, String), String> {
    let normalized_entry = configured_entry.replace('\\', "/");
    let entry_is_html = normalized_entry.to_ascii_lowercase().ends_with(".html");

    if mode_output_dir.join(configured_entry).is_file() {
        let kind = if entry_is_html {
            EntryKind::Iframe
        } else {
            EntryKind::Module
        };
        return Ok((kind, normalized_entry));
    }

    if mode_output_dir.join("index.html").is_file() {
        eprintln!(
            "Warning: '{configured_entry}' was not found; falling back to index.html (iframe). \
             Set `entry` in menv.toml for single-file module builds."
        );
        return Ok((EntryKind::Iframe, "index.html".to_owned()));
    }

    Err(format!(
        "no entry found: expected '{}' or 'index.html' in '{}'",
        configured_entry,
        mode_output_dir.display()
    ))
}

/// Convert build metadata into the lightweight mode record stored in the manifest.
fn map_to_manifest_mode(branch_id: &str, meta: &BuildMeta) -> ManifestMode {
    let entry = meta
        .entry
        .as_ref()
        .map(|entry| format!("branches/{branch_id}/{}/{entry}", meta.mode));

    ManifestMode {
        kind: meta.kind,
        sha: meta.sha.clone(),
        base_sha: meta.base_sha.clone(),
        status: meta.status,
        entry,
        built_at: meta.built_at,
        error: meta.error.clone(),
        conflict_files: meta.conflict_files.clone(),
    }
}

/// Make sure the output directory is ignored by git without editing tracked files.
///
/// Adds the repo-relative output path to `.git/info/exclude`, but only when no
/// existing ignore rule already covers it. Paths outside the repository, or the
/// repository root itself, are left alone.
fn ignore_output_directory(repo_dir: &Path, output_dir: &Path) -> Result<(), String> {
    let (Ok(canonical_repo), Ok(canonical_output)) =
        (fs::canonicalize(repo_dir), fs::canonicalize(output_dir))
    else {
        return Ok(());
    };

    let Ok(relative_output) = canonical_output.strip_prefix(&canonical_repo) else {
        return Ok(());
    };

    let relative_output = relative_output.to_string_lossy().replace('\\', "/");
    if relative_output.is_empty() || relative_output.starts_with("..") {
        return Ok(());
    }

    if git::is_path_ignored(repo_dir, &relative_output) {
        return Ok(());
    }

    if git::add_to_exclude(repo_dir, &relative_output)? {
        println!("Added '{relative_output}' to .git/info/exclude.");
    }

    Ok(())
}

/// Shorten a commit SHA for console output.
fn shorten_sha(sha: &str) -> &str {
    &sha[..sha.len().min(8)]
}
