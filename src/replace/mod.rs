use std::path::{Path, PathBuf};

pub(crate) struct Inline {
    pub(crate) manifest: String,
    pub(crate) file: PathBuf,
}

pub(crate) fn prepare(home: &Path, name: &str) -> Option<Inline> {
    let file = super::skills::single_entry(home, name)?;
    // Skill names are restricted to ASCII letters, digits and hyphens.
    let manifest = format!(r#"<skill name="{name}"><file path="SKILL.md"/></skill>"#);
    Some(Inline { manifest, file })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_entry_is_manifest_plus_original_file() {
        let home = std::env::temp_dir().join(format!("cliparcel-entry-{}", std::process::id()));
        let entry = home.join(".agents/skills/review/SKILL.md");
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        std::fs::write(&entry, b"original Markdown").unwrap();
        let delivery = prepare(&home, "review");
        std::fs::remove_dir_all(home).unwrap();
        let delivery = delivery.expect("exact installed name");
        assert_eq!(
            delivery.manifest,
            r#"<skill name="review"><file path="SKILL.md"/></skill>"#
        );
        assert_eq!(delivery.file, entry);
    }
}
