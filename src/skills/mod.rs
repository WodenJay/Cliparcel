use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const ENTRY: &str = "SKILL.md";
const LOCATIONS: &[&str] = &[
    ".agents",
    ".codex",
    ".claude",
    ".pi",
    ".pi/agent",
    ".opencode",
];

pub(crate) struct Skill {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
}

pub(crate) fn snapshot(home: &Path) -> Vec<Skill> {
    let mut skills = BTreeMap::new();
    // Keep the first installation: root order, singular before plural, then sorted DFS.
    for location in LOCATIONS {
        for spelling in ["skill", "skills"] {
            let path = home.join(location).join(spelling);
            if let Ok(root) = path.canonicalize() {
                discover(&path, &root, true, &mut skills);
            }
        }
    }
    skills
        .into_iter()
        .map(|(name, path)| Skill { name, path })
        .collect()
}

fn discover(path: &Path, resolved: &Path, descend: bool, skills: &mut BTreeMap<String, PathBuf>) {
    let Ok(entries) = children(path) else { return };
    if entries.iter().any(|entry| {
        entry.file_name() == ENTRY
            && entry
                .path()
                .canonicalize()
                .is_ok_and(|entry| entry.starts_with(resolved) && entry.is_file())
    }) {
        if let Some(name) = path.file_name().and_then(|name| name.to_str())
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            skills.entry(name.into()).or_insert_with(|| path.into());
        }
        return;
    }
    if descend {
        for entry in entries {
            let path = entry.path();
            if let Ok(target) = path.canonicalize()
                && target.is_dir()
            {
                // A linked directory can be an installation, not a search subtree.
                discover(
                    &path,
                    &target,
                    target == resolved.join(entry.file_name()),
                    skills,
                );
            }
        }
    }
}

fn children(path: &Path) -> io::Result<Vec<fs::DirEntry>> {
    let mut entries = path.read_dir()?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    Ok(entries)
}

pub(crate) struct Entry {
    pub(crate) relative: PathBuf,
    pub(crate) is_dir: bool,
}

impl Skill {
    // Keep empty directories for archive preparation. Paths are logical, not resolved aliases.
    pub(crate) fn entries(&self) -> io::Result<Vec<Entry>> {
        let root = self.path.canonicalize()?;
        let mut entries = Vec::new();
        collect(
            &self.path,
            Path::new(""),
            &root,
            &mut vec![root.clone()],
            &mut entries,
        )?;
        Ok(entries)
    }
}

fn collect(
    path: &Path,
    relative: &Path,
    root: &Path,
    ancestors: &mut Vec<PathBuf>,
    result: &mut Vec<Entry>,
) -> io::Result<()> {
    for child in children(path)? {
        let path = child.path();
        let resolved = match path.canonicalize() {
            Ok(resolved) => resolved,
            Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Err(error),
            Err(_) => continue, // Broken links and link-only cycles have no file to attach.
        };
        if !resolved.starts_with(root) {
            continue;
        }
        let metadata = resolved.metadata()?;
        let relative = relative.join(child.file_name());
        if metadata.is_dir() && !ancestors.contains(&resolved) {
            result.push(Entry {
                relative: relative.clone(),
                is_dir: true,
            });
            ancestors.push(resolved);
            collect(&path, &relative, root, ancestors, result)?;
            ancestors.pop();
        } else if metadata.is_file() {
            result.push(Entry {
                relative,
                is_dir: false,
            });
        }
    }
    Ok(())
}
