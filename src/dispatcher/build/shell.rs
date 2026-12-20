//! Generation of the static boot screen embedded in the binary.

use std::{fs, path::Path};

/// The boot screen is compiled into the binary so `menv build` does not depend
/// on external asset files existing next to the executable.
const BOOT_SCREEN_HTML: &str = include_str!("shell.html");

/// Write the boot screen as `index.html` in the output root.
pub fn write_boot_screen(output_dir: &Path) -> Result<(), String> {
    let path = output_dir.join("index.html");
    fs::write(&path, BOOT_SCREEN_HTML)
        .map_err(|err| format!("failed to write '{}': {err}", path.display()))
}
