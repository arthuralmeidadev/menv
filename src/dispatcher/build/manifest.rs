//! Shared metadata types for the build pipeline and the generated boot screen.

use std::{collections::BTreeMap, fs, path::Path};

use serde::{Deserialize, Serialize};

/// How the boot screen should load a built branch artifact.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    /// A single ES module loaded with dynamic `import()`.
    Module,
    /// A regular HTML entry loaded inside an `<iframe>`.
    Iframe,
}

/// Outcome of building one `(branch, mode)` pair.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ModeStatus {
    Ok,
    Failed,
    Conflict,
}

/// Metadata stored next to a mode's artifacts (`.meta.json`).
///
/// The same record doubles as the incremental-build cache key: a mode is skipped
/// when `status` is `Ok` and `sha`, `base_sha`, `deps_hash` and `build_hash`
/// still match the current inputs.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuildMeta {
    /// Sanitized branch identifier used in output paths and URLs.
    pub id: String,
    /// Real git branch name, kept for diagnostics and git commands.
    pub branch: String,
    pub alias: Option<String>,
    /// Build variant: `isolated` or `merged`.
    pub mode: String,
    /// Present only for successful builds.
    pub kind: Option<EntryKind>,
    /// Commit that was built. In merged mode this is the synthetic merge commit.
    pub sha: Option<String>,
    /// Base branch commit used by merged mode.
    pub base_sha: Option<String>,
    /// Hash of the package/lock files installed in the worktree.
    pub deps_hash: Option<String>,
    /// Hash of scripts and build settings used for this artifact.
    pub build_hash: String,
    pub status: ModeStatus,
    /// Entry file relative to the mode output directory.
    pub entry: Option<String>,
    pub built_at: u64,
    pub error: Option<String>,
    #[serde(default)]
    pub conflict_files: Vec<String>,
    /// Files copied from `dist_dir` with their content hashes, used to validate
    /// that the cached artifact is still complete before skipping a rebuild.
    #[serde(default)]
    pub artifacts: Option<Vec<ArtifactFile>>,
}

/// One copied artifact file relative to its mode output directory.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactFile {
    pub path: String,
    pub sha256: String,
}

/// Manifest written to the output root for the boot screen (`manifest.json`).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub generated_at: u64,
    pub base_branch: Option<String>,
    pub base_sha: Option<String>,
    pub menv_version: String,
    pub root_selector: String,
    pub branches: Vec<ManifestBranch>,
}

/// A branch entry in the manifest.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestBranch {
    pub id: String,
    pub name: String,
    pub alias: Option<String>,
    /// Keyed by mode name (`isolated`, `merged`) so the boot screen can list
    /// whichever modes were built for this branch.
    pub modes: BTreeMap<String, ManifestMode>,
}

/// A mode entry inside a manifest branch.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestMode {
    pub kind: Option<EntryKind>,
    pub sha: Option<String>,
    pub base_sha: Option<String>,
    pub status: ModeStatus,
    /// Entry path relative to the output root, e.g. `branches/feature__a/isolated/index.js`.
    pub entry: Option<String>,
    pub built_at: u64,
    pub error: Option<String>,
    pub conflict_files: Vec<String>,
}

/// Serialize `value` as pretty-printed JSON, creating parent directories as needed.
pub fn write_json_file<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let json = serde_json::to_string_pretty(value)
        .map_err(|err| format!("failed to serialize JSON for '{}': {err}", path.display()))?;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("failed to create '{}': {err}", parent.display()))?;
    }

    fs::write(path, format!("{json}\n"))
        .map_err(|err| format!("failed to write '{}': {err}", path.display()))
}

/// Read a `.meta.json` cache record, returning `None` when it is missing or corrupt.
pub fn read_build_meta(path: &Path) -> Option<BuildMeta> {
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}
