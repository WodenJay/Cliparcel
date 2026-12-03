mod config;

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use tempfile::TempDir;
use zip::{ZipWriter, write::SimpleFileOptions};

use super::skills::{Entry, Skill};

pub(crate) enum Delivery {
    Inline(Inline),
    Zip(Archive),
}

pub(crate) struct Archive {
    directory: TempDir,
    filename: String,
}

impl Archive {
    pub(crate) fn path(&self) -> PathBuf {
        self.directory.path().join(&self.filename)
    }

    pub(crate) fn into_directory(self) -> TempDir {
        self.directory
    }
}

#[derive(Debug)]
pub(crate) enum PrepareError {
    Configuration(String),
    Inline(io::Error),
    Zip(io::Error),
}

impl std::fmt::Display for PrepareError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Configuration(error) => write!(f, "Invalid Cliparcel configuration: {error}"),
            Self::Inline(error) => write!(f, "Can't prepare Skill: {error}"),
            Self::Zip(error) => write!(f, "Can't prepare .zip: {error}"),
        }
    }
}

pub(crate) struct Inline {
    pub(crate) manifest: String,
    pub(crate) files: Vec<PathBuf>,
    pub(crate) directory: TempDir,
}

pub(crate) fn prepare(
    home: &Path,
    skill: &Skill,
    open: impl Fn(&Path) -> io::Result<File>,
) -> Result<Delivery, PrepareError> {
    let mode = config::mode(home, &skill.name).map_err(PrepareError::Configuration)?;
    let prepare = || {
        let entries = skill.entries()?;
        if !entries
            .iter()
            .any(|entry| !entry.is_dir && entry.relative == Path::new("SKILL.md"))
        {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "SKILL.md is missing",
            ));
        }
        match mode {
            config::Mode::Inline => inline(skill, entries, open).map(Delivery::Inline),
            config::Mode::Zip => archive(skill, entries, open).map(Delivery::Zip),
        }
    };
    prepare().map_err(match mode {
        config::Mode::Inline => PrepareError::Inline,
        config::Mode::Zip => PrepareError::Zip,
    })
}

fn archive(
    skill: &Skill,
    entries: Vec<Entry>,
    open: impl Fn(&Path) -> io::Result<File>,
) -> io::Result<Archive> {
    let archive = Archive {
        directory: tempfile::Builder::new().prefix("cliparcel-").tempdir()?,
        filename: format!("{}.zip", skill.name),
    };
    let mut zip = ZipWriter::new(File::create_new(archive.path())?);
    let options = SimpleFileOptions::default();
    zip.add_directory(format!("{}/", skill.name), options)?;
    for entry in entries {
        let path = relative_name(&entry.relative)
            .filter(|path| !path.contains('\\'))
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Invalid ZIP entry path"))?;
        let name = format!("{}/{path}", skill.name);
        if entry.is_dir {
            zip.add_directory(name, options)?;
        } else {
            let mut file = open(&entry.resolved)?;
            zip.start_file(
                name,
                options.large_file(file.metadata()?.len() >= u32::MAX.into()),
            )?;
            io::copy(&mut file, &mut zip)?;
        }
    }
    zip.finish()?;
    Ok(archive)
}

fn relative_name(path: &Path) -> Option<String> {
    let parts = path
        .iter()
        .map(|part| part.to_str())
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

fn inline(
    skill: &Skill,
    entries: Vec<Entry>,
    open: impl Fn(&Path) -> io::Result<File>,
) -> io::Result<Inline> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "Skill path is not valid XML text",
        )
    };
    let directory = tempfile::Builder::new().prefix("cliparcel-").tempdir()?;
    let root = directory.path().join(&skill.name);
    let mut files = Vec::new();
    for entry in entries {
        if !entry.is_dir {
            let path = root.join(&entry.relative);
            fs::create_dir_all(path.parent().unwrap())?;
            io::copy(&mut open(&entry.resolved)?, &mut File::create_new(&path)?)?;
            files.push((relative_name(&entry.relative).ok_or_else(invalid)?, path));
        }
    }
    files.sort_by(|a, b| (a.0 != "SKILL.md", &a.0).cmp(&(b.0 != "SKILL.md", &b.0)));
    let mut manifest = String::from("<skill name=\"");
    attribute(&mut manifest, &skill.name).ok_or_else(invalid)?;
    manifest.push_str("\">");
    for (path, _) in &files {
        manifest.push_str("<file path=\"");
        attribute(&mut manifest, path).ok_or_else(invalid)?;
        manifest.push_str("\"/>");
    }
    manifest.push_str("</skill>");
    Ok(Inline {
        manifest,
        files: files.into_iter().map(|(_, file)| file).collect(),
        directory,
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
