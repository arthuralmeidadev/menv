use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

#[derive(Args, Debug)]
pub struct BuildArgs {
    /// Path to the menv TOML configuration file.
    #[arg(long, short, default_value = "menv.toml")]
    pub config: PathBuf,

    /// Repository directory to build.
    #[arg(long, short, default_value = ".")]
    pub input_dir: PathBuf,

    /// Output directory, relative to the input directory unless absolute.
    #[arg(long, short, default_value = "menv_dist")]
    pub output_dir: PathBuf,
}

#[derive(Args, Debug)]
pub struct ServeArgs {
    /// Repository directory that contains the build output.
    #[arg(long, short, default_value = ".")]
    pub input_dir: PathBuf,

    /// Build output directory to serve, relative to the input directory unless absolute.
    #[arg(long, short, default_value = "menv_dist")]
    pub output_dir: PathBuf,

    /// TCP port to listen on.
    #[arg(long, short, default_value_t = 3000)]
    pub port: u16,

    /// Address to bind. Use 127.0.0.1 for local access only, or 0.0.0.0 to expose on the network.
    #[arg(long, default_value = "127.0.0.1")]
    pub host: String,

    /// Do not open the default browser automatically.
    #[arg(long)]
    pub no_open: bool,
}

#[derive(Args, Debug)]
pub struct CleanArgs {
    /// Repository directory whose build output and cache should be removed.
    #[arg(long, short, default_value = ".")]
    pub input_dir: PathBuf,

    /// Build output directory to remove, relative to the input directory unless absolute.
    #[arg(long, short, default_value = "menv_dist")]
    pub output_dir: PathBuf,

    /// Print what would be removed without deleting anything.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Build every configured branch in isolated and merged modes.
    Build(BuildArgs),

    /// Serve the generated build output over HTTP and open it in a browser.
    Serve(ServeArgs),

    /// Remove the generated build output and cached worktrees for this repository.
    Clean(CleanArgs),
}

#[derive(Parser, Debug)]
#[command(author="rthi_dev - Arthur Almeida", name = "menv", version, about="Build and preview multiple git branches side by side", long_about=None)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}
