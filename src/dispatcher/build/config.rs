//! Build configuration loaded from `menv.toml`.

use std::{fs, path::Path};

use serde::Deserialize;

/// One branch to build, with an optional per-branch build command override.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitBranch {
    /// Branch name as git knows it (for example `feature/login`).
    pub name: String,
    /// Display name used on the boot screen.
    pub alias: Option<String>,
    /// Build command used instead of the top-level `build_script`.
    pub build_script: Option<String>,
}

/// Project build settings. Optional fields fall back to defaults in `build.rs`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Shell command that builds the project (default: `npm run build`).
    pub build_script: Option<String>,
    /// Shell command that installs dependencies; auto-detected when omitted.
    pub install_script: Option<String>,
    /// Branch that feature branches are merged onto (default: `test`).
    pub base_branch: Option<String>,
    /// Bundler environment mode exposed as `{mode}`/`MENV_ENV_MODE` (default: `test`).
    pub env_mode: Option<String>,
    /// Directory the build script writes to, relative to the worktree (default: `dist`).
    pub dist_dir: Option<String>,
    /// Entry file to look for inside `dist_dir` (default: `index.js`).
    pub entry: Option<String>,
    /// DOM selector the boot screen provides for the mounted app (default: `#root`).
    pub root_selector: Option<String>,
    /// Branches to build; every branch is built in isolated and merged modes.
    pub git_branches: Vec<GitBranch>,
}

impl Config {
    /// Read and parse the TOML configuration.
    ///
    /// Returns a readable error instead of exiting so the build entry point owns
    /// process termination and output formatting.
    pub fn read_from_path(path: &Path) -> Result<Self, String> {
        if !path.exists() {
            return Err(format!(
                "configuration file '{}' was not found (create a menv.toml or pass --config)",
                path.display()
            ));
        }

        let file_content = fs::read_to_string(path).map_err(|err| {
            format!(
                "failed to read configuration file '{}': {err}",
                path.display()
            )
        })?;

        toml::from_str(&file_content).map_err(|err| {
            format!(
                "failed to parse configuration file '{}': {err}",
                path.display()
            )
        })
    }
}
