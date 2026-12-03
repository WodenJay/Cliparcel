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
    let mut entries = root.path().read_dir().ok()?;
    let entry = entries.next()?.ok()?;
    (entries.next().is_none()
        && entry.file_name() == "SKILL.md"
        && entry.file_type().ok()?.is_file())
    .then(|| entry.path())
}
