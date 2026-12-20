//! Shared terminal output helpers built on `indicatif`.
//!
//! Interactive terminals get live progress bars and spinners. When stdout or
//! stderr is redirected (CI logs, tests, pipes), the same operations fall back
//! to plain line output so scripts keep stable, readable logs.

use std::{
    borrow::Cow,
    env,
    io::{self, IsTerminal},
    time::Duration,
};

use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};

const BAR_TEMPLATE: &str = "{spinner:.cyan} [{elapsed_precise}] [{bar:28.cyan/blue}] {pos:>2}/{len} {percent:>3}%  {wide_msg}";
const SPINNER_TEMPLATE: &str = "{spinner:.cyan} {wide_msg}";
const BAR_CHARS: &str = "█░";

/// Console helper that either drives an `indicatif` progress bar or prints
/// plain lines when a fully interactive terminal is not available.
pub struct Ui {
    bar: Option<ProgressBar>,
}

impl Ui {
    /// Plain, non-interactive output.
    pub fn plain() -> Self {
        Self { bar: None }
    }

    /// Bounded progress bar for a known number of steps.
    pub fn progress(len: u64) -> Self {
        if !progress_supported() || len == 0 {
            return Self::plain();
        }

        let style = ProgressStyle::with_template(BAR_TEMPLATE)
            .expect("progress bar template must be valid")
            .progress_chars(BAR_CHARS);
        let bar = ProgressBar::with_draw_target(Some(len), ProgressDrawTarget::stderr())
            .with_style(style);
        bar.enable_steady_tick(Duration::from_millis(100));
        Self { bar: Some(bar) }
    }

    /// Unbounded spinner for short or indeterminate steps.
    pub fn spinner() -> Self {
        if !progress_supported() {
            return Self::plain();
        }

        let style =
            ProgressStyle::with_template(SPINNER_TEMPLATE).expect("spinner template must be valid");
        let bar =
            ProgressBar::with_draw_target(None, ProgressDrawTarget::stderr()).with_style(style);
        bar.enable_steady_tick(Duration::from_millis(100));
        Self { bar: Some(bar) }
    }

    /// Whether a live `indicatif` widget is currently active.
    pub fn is_interactive(&self) -> bool {
        self.bar.is_some()
    }

    /// Update the active progress widget message.
    pub fn set_message(&self, message: impl Into<Cow<'static, str>>) {
        if let Some(bar) = &self.bar {
            bar.set_message(message);
        }
    }

    /// Advance the active progress widget.
    pub fn inc(&self, delta: u64) {
        if let Some(bar) = &self.bar {
            bar.inc(delta);
        }
    }

    /// Print a status line without corrupting an active progress bar.
    pub fn println(&self, message: impl AsRef<str>) {
        match &self.bar {
            Some(bar) => bar.suspend(|| println!("{}", message.as_ref())),
            None => println!("{}", message.as_ref()),
        }
    }

    /// Print a warning/error line without corrupting an active progress bar.
    pub fn eprintln(&self, message: impl AsRef<str>) {
        match &self.bar {
            Some(bar) => bar.suspend(|| eprintln!("{}", message.as_ref())),
            None => eprintln!("{}", message.as_ref()),
        }
    }

    /// Temporarily clear the progress widget while running a closure that
    /// writes to the terminal (for example an inherited child process).
    pub fn suspend<R>(&self, f: impl FnOnce() -> R) -> R {
        match &self.bar {
            Some(bar) => bar.suspend(f),
            None => f(),
        }
    }

    /// Remove the progress widget from the terminal.
    pub fn finish_and_clear(&self) {
        if let Some(bar) = &self.bar {
            bar.finish_and_clear();
        }
    }
}

fn progress_supported() -> bool {
    if !io::stdout().is_terminal() || !io::stderr().is_terminal() {
        return false;
    }

    if env::var_os("TERM").is_some_and(|term| term == "dumb") {
        return false;
    }

    true
}
