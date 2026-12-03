#[path = "replace/discover.rs"]
mod discover;
#[cfg(not(windows))]
#[path = "../src/replace/mod.rs"]
mod replace;
#[cfg(not(windows))]
#[path = "../src/skills/mod.rs"]
mod skills;
#[cfg(not(windows))]
#[path = "../src/trigger/mod.rs"]
#[allow(dead_code)]
mod trigger;
#[cfg(windows)]
use scenario::app::{replace, skills};

#[cfg(windows)]
#[path = "replace/scenario.rs"]
mod scenario;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    scenario::main()
}

#[cfg(not(windows))]
fn main() {
    discover::portable();
}
