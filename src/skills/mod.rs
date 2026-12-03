use std::path::{Path, PathBuf};

pub(crate) fn single_entry(home: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    // Directory names must match exactly even on case-insensitive installations.
    let root = home
        .join(".agents")
        .join("skills")
        .read_dir()
        .ok()?
        .filter_map(std::result::Result::ok)
        .find(|entry| entry.file_name() == name)?;
    entry_file(&root.path())
}

pub(crate) fn names(home: &Path) -> impl Iterator<Item = String> {
    home.join(".agents/skills")
        .read_dir()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            entry_file(&entry.path()).is_some().then_some(name)
        })
}

fn entry_file(root: &Path) -> Option<PathBuf> {
    let mut entries = root.read_dir().ok()?;
    let entry = entries.next()?.ok()?;
    (entries.next().is_none()
        && entry.file_name() == "SKILL.md"
        && entry.file_type().ok()?.is_file())
    .then(|| entry.path())
}
