use std::path::{Path, PathBuf};

pub(crate) fn single_entry(home: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return None;
    }
    let root = home.join(".agents").join("skills").join(name);
    let mut entries = root.read_dir().ok()?;
    let entry = entries.next()?.ok()?;
    (entries.next().is_none()
        && entry.file_name() == "SKILL.md"
        && entry.file_type().ok()?.is_file())
    .then(|| entry.path())
}
