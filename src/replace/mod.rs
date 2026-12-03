use std::path::{Path, PathBuf};

pub(crate) struct Inline {
    pub(crate) manifest: String,
    pub(crate) files: Vec<PathBuf>,
}

pub(crate) fn prepare(home: &Path, name: &str) -> Option<Inline> {
    let skill = super::skills::snapshot(home)
        .into_iter()
        .find(|skill| skill.name == name)?;
    let mut files = Vec::new();
    for entry in skill.entries().ok()? {
        if !entry.is_dir {
            let parts = entry
                .relative
                .iter()
                .map(|part| part.to_str())
                .collect::<Option<Vec<_>>>()?;
            files.push((parts.join("/"), skill.path.join(entry.relative)));
        }
    }
    files.sort_by(|a, b| (a.0 != "SKILL.md", &a.0).cmp(&(b.0 != "SKILL.md", &b.0)));
    if files.first()?.0 != "SKILL.md" {
        return None;
    }
    let mut manifest = String::from("<skill name=\"");
    attribute(&mut manifest, &skill.name)?;
    manifest.push_str("\">");
    for (path, _) in &files {
        manifest.push_str("<file path=\"");
        attribute(&mut manifest, path)?;
        manifest.push_str("\"/>");
    }
    manifest.push_str("</skill>");
    Some(Inline {
        manifest,
        files: files.into_iter().map(|(_, file)| file).collect(),
    })
}

fn attribute(xml: &mut String, value: &str) -> Option<()> {
    for ch in value.chars() {
        match ch {
            '&' => xml.push_str("&amp;"),
            '<' => xml.push_str("&lt;"),
            '>' => xml.push_str("&gt;"),
            '"' => xml.push_str("&quot;"),
            '\'' => xml.push_str("&apos;"),
            '\t' => xml.push_str("&#9;"),
            '\n' => xml.push_str("&#10;"),
            '\r' => xml.push_str("&#13;"),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => return None,
            _ => xml.push(ch),
        }
    }
    Some(())
}
