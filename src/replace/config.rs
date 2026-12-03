use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use serde::Deserialize;

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Mode {
    #[default]
    Inline,
    Zip,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Config {
    default_mode: Mode,
    skills: BTreeMap<String, SkillConfig>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillConfig {
    mode: Mode,
}

pub(super) fn mode(home: &Path, name: &str) -> Result<Mode, String> {
    let parent = home.join(".cliparcel");
    match parent.symlink_metadata() {
        Ok(_) if parent.is_dir() => {}
        Ok(_) => return Err(format!("{} is not a directory", parent.display())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Mode::default()),
        Err(error) => return Err(error.to_string()),
    }
    let path = parent.join("config.toml");
    let config: Config = match fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(|error| error.to_string())?,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                && path
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound) =>
        {
            Config::default()
        }
        Err(error) => return Err(error.to_string()),
    };
    Ok(config
        .skills
        .get(name)
        .map_or(config.default_mode, |skill| skill.mode))
}
