pub mod build;
pub mod clean;
pub mod serve;

use crate::cli::{Cli as Args, Commands};

pub fn handle_command(args: Args) {
    match args.command {
        Commands::Build(build_args) => build::build(build_args),
        Commands::Serve(serve_args) => serve::serve(serve_args),
        Commands::Clean(clean_args) => clean::clean(clean_args),
    }
}
