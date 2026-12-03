#[cfg(windows)]
#[path = "replace/scenario.rs"]
mod scenario;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    scenario::main()
}

#[cfg(not(windows))]
fn main() {}
