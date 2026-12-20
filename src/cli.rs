use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

#[derive(Args, Debug)]
pub struct BuildArgs {
    /// Path to the menv TOML configuration file.
    #[arg(long, short, default_value = "menv.toml", value_name = "PATH")]
    pub config: PathBuf,

    /// Repository directory to build.
    #[arg(long, short, default_value = ".", value_name = "DIR")]
    pub input_dir: PathBuf,

    /// Output directory, relative to --input-dir unless absolute.
    #[arg(long, short, default_value = "menv_dist", value_name = "DIR")]
    pub output_dir: PathBuf,
}

#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Path to the menv TOML configuration file used when an automatic build is needed.
    #[arg(long, short, default_value = "menv.toml", value_name = "PATH")]
    pub config: PathBuf,

    /// Repository directory that contains the build output.
    #[arg(long, short, default_value = ".", value_name = "DIR")]
    pub input_dir: PathBuf,

    /// Build output directory to serve, relative to --input-dir unless absolute.
    #[arg(long, short, default_value = "menv_dist", value_name = "DIR")]
    pub output_dir: PathBuf,

    /// TCP port to listen on. Use 0 to let the OS choose a free port.
    #[arg(long, short, default_value_t = 3000, value_name = "PORT")]
    pub port: u16,

    /// Address to bind. Use 127.0.0.1 for local access only, or 0.0.0.0 to expose on the network.
    #[arg(long, default_value = "127.0.0.1", value_name = "ADDRESS")]
    pub host: String,

    /// Open the default browser automatically after the server starts (disabled by default).
    #[arg(long)]
    pub auto_open: bool,
}

#[derive(Args, Debug)]
pub struct CleanArgs {
    /// Repository directory whose build output and cache should be removed.
    #[arg(long, short, default_value = ".", value_name = "DIR")]
    pub input_dir: PathBuf,

    /// Build output directory to remove, relative to --input-dir unless absolute.
    #[arg(long, short, default_value = "menv_dist", value_name = "DIR")]
    pub output_dir: PathBuf,

    /// Print what would be removed without deleting anything.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Build every configured branch in isolated and merged modes.
    #[command(
        long_about = "Builds every branch listed in menv.toml in two modes:\n\n  isolated  the branch commit as-is\n  merged    the branch merged onto the configured base branch\n\nBuilds run in detached worktrees outside your repository. Installed dependencies and unchanged artifacts are reused incrementally, so repeated runs are fast. A progress bar and per-mode status are printed while building.\n\nA failed mode makes the command exit 1 after still writing the manifest and other artifacts; merge conflicts are recorded as conflicts and do not fail the run.",
        after_help = "EXAMPLES:\n  menv build\n  menv build --config menv.ci.toml\n  menv build --input-dir ../app --output-dir preview\n\nEXIT CODES:\n  0  no failed modes (conflicts, skipped branches, and warnings are allowed)\n  1  fatal error or at least one mode failed"
    )]
    Build(BuildArgs),

    /// Serve build output over HTTP, building automatically if needed.
    #[command(
        long_about = "Serves the generated build output directory over HTTP so you can browse the menv boot screen and branch previews.\n\nIf the output directory has no manifest.json, menv runs `build` automatically first using --config, --input-dir and --output-dir. The browser is NOT opened automatically by default; pass --auto-open to launch it.",
        after_help = "EXAMPLES:\n  menv serve\n  menv serve --port 8080\n  menv serve --auto-open\n  menv serve --input-dir ../app --output-dir preview --port 4173\n\nPress Ctrl+C to stop the server."
    )]
    Serve(ServeArgs),

    /// Remove the generated build output and cached worktrees for this repository.
    #[command(
        long_about = "Removes the generated build output directory and this repository's menv cache, including persistent detached worktrees and installed dependencies.\n\nRegistered worktrees under the cache are unregistered with git before their directories are deleted. The command is idempotent and reports nothing to clean when no output or cache exists.",
        after_help = "EXAMPLES:\n  menv clean\n  menv clean --dry-run\n  menv clean --input-dir ../app --output-dir preview\n\nSAFETY:\n  clean refuses to delete the repository root, a parent containing it, or another git repository."
    )]
    Clean(CleanArgs),
}

#[derive(Parser, Debug)]
#[command(
    name = "menv",
    version,
    author = "rthi_dev - Arthur Almeida",
    about = "Build and preview multiple git branches side by side",
    long_about = "menv builds and previews multiple git branches side by side.\n\nFor each configured branch, menv produces an isolated build and a merged build (the branch merged onto a base branch) without touching your working tree or branches. `menv serve` serves a boot screen where you can browse builds, inspect conflicts and failures, switch languages automatically from the browser, and share pinned links.",
    after_help = "QUICK START:\n  menv build\n  menv serve\n\nRun `menv <COMMAND> --help` for command options and examples.\nConfiguration lives in menv.toml; see the README for the full reference."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}
