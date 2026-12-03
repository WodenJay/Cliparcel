use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "cliparcel-discovery-{}-{nonce}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn write(home: &Path, path: &str, bytes: &[u8]) -> PathBuf {
    let path = home.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    path
}

#[cfg(windows)]
use super::scenario::app::windows::replace::open_skill_file;

#[cfg(not(windows))]
fn open_skill_file(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

pub(super) fn portable() {
    let home = Home::new();
    archive_modes(&home.0);
    selected_installation(&Home::new().0);
    let home = Home::new();
    exercise(&home.0, |name| {
        let skills = super::skills::snapshot(&home.0);
        let skill = skills.iter().find(|skill| skill.name == name)?;
        let super::replace::Delivery::Inline(inline) =
            super::replace::prepare(&home.0, skill, open_skill_file).unwrap()
        else {
            panic!("expected inline delivery");
        };
        let files = inline
            .files
            .into_iter()
            .map(|path| {
                let bytes = std::fs::read(&path).unwrap();
                (path, bytes)
            })
            .collect();
        drop(inline.directory);
        Some((inline.manifest, files))
    });
}

fn selected_installation(home: &Path) {
    use super::replace::{Delivery, prepare};

    let original = write(home, "original/SKILL.md", b"original");
    let replacement = write(home, "replacement/SKILL.md", b"replacement");
    let link = home.join(".agents/skills/retarget");
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    link_dir(&link, original.parent().unwrap());
    let skills = super::skills::snapshot(home);
    let skill = skills
        .iter()
        .find(|skill| skill.name == "retarget")
        .unwrap();
    std::fs::rename(&link, link.with_file_name("elsewhere")).unwrap();
    link_dir(&link, replacement.parent().unwrap());
    let Delivery::Inline(inline) = prepare(home, skill, open_skill_file).unwrap() else {
        panic!("expected inline delivery");
    };
    assert_eq!(std::fs::read(&inline.files[0]).unwrap(), b"original");
    std::fs::write(&original, b"subsequent edit").unwrap();
    assert_eq!(std::fs::read(&inline.files[0]).unwrap(), b"original");
}

fn archive_modes(home: &Path) {
    use super::replace::{Delivery, PrepareError, prepare};

    let root = home.join(".agents/skills/review");
    archive_fixture(&root);
    let skills = super::skills::snapshot(home);
    let skill = skills.iter().find(|skill| skill.name == "review").unwrap();
    let delivery = || prepare(home, skill, open_skill_file);
    assert!(matches!(delivery(), Ok(Delivery::Inline(_))));
    let config = write(home, ".cliparcel/config.toml", b"default_mode = 'zip'\n");
    let Delivery::Zip(archive) = delivery().unwrap() else {
        panic!("expected ZIP delivery");
    };
    let path = archive.path();
    assert_eq!(path.file_name().unwrap(), "review.zip");
    check_archive(&std::fs::read(&path).unwrap());
    drop(archive.into_directory());
    assert!(!path.exists());

    std::fs::write(
        &config,
        "default_mode = 'zip'\n[skills.review]\nmode = 'inline'\n",
    )
    .unwrap();
    assert!(matches!(delivery(), Ok(Delivery::Inline(_))));
    std::fs::write(&config, "[skills.review]\nmode = 'zip'\n").unwrap();
    assert!(matches!(delivery(), Ok(Delivery::Zip(_))));
    for invalid in [
        "[",
        "default_mode = 'unknown'",
        "[skills.other]\nmode = true",
        "defaut_mode = 'zip'",
    ] {
        std::fs::write(&config, invalid).unwrap();
        assert!(matches!(delivery(), Err(PrepareError::Configuration(_))));
    }
    std::fs::remove_file(&config).unwrap();
    std::fs::create_dir(&config).unwrap();
    assert!(matches!(delivery(), Err(PrepareError::Configuration(_))));
    std::fs::remove_dir(&config).unwrap();
    std::fs::remove_dir(config.parent().unwrap()).unwrap();
    std::fs::write(config.parent().unwrap(), "not a directory").unwrap();
    assert!(matches!(delivery(), Err(PrepareError::Configuration(_))));
    std::fs::remove_file(config.parent().unwrap()).unwrap();
    link_dir(config.parent().unwrap(), &home.join("nonexistent"));
    assert!(matches!(delivery(), Err(PrepareError::Configuration(_))));
}

pub(super) fn archive_fixture(root: &Path) {
    write(root, "SKILL.md", b"# Review\r\n");
    write(root, "assets/nested/raw.bin", &[0, 255, 128, 13, 10]);
    std::fs::create_dir_all(root.join("assets/empty")).unwrap();
}

pub(super) fn check_archive(bytes: &[u8]) {
    let target = Home::new();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    assert_eq!(archive.len(), 6);
    archive.extract(&target.0).unwrap();
    let review = target.0.join("review");
    assert_eq!(
        std::fs::read(review.join("SKILL.md")).unwrap(),
        b"# Review\r\n"
    );
    assert_eq!(
        std::fs::read(review.join("assets/nested/raw.bin")).unwrap(),
        [0, 255, 128, 13, 10]
    );
    assert_eq!(
        std::fs::read_dir(review.join("assets/empty"))
            .unwrap()
            .count(),
        0
    );
}

type Delivery = (String, Vec<(PathBuf, Vec<u8>)>);

pub(super) fn exercise(home: &Path, mut deliver: impl FnMut(&str) -> Option<Delivery>) {
    assert!(deliver("packet").is_none());
    write(home, ".codex/skill/collection/packet/SKILL.md", b"codex");
    write(home, ".codex/skill/later/packet/SKILL.md", b"later");
    assert_single(deliver("packet"), "packet", b"codex");

    let entry = write(home, "linked-source/SKILL.md", b"initial");
    let linked = home.join(".agents/skills/packet");
    std::fs::create_dir_all(linked.parent().unwrap()).unwrap();
    link_dir(&linked, entry.parent().unwrap());
    assert_single(deliver("packet"), "packet", b"initial");

    std::fs::write(&entry, b"edited").unwrap();
    write(home, "linked-source/A & 'B'/bytes.bin", &[0, 255, 1]);
    write(home, "linked-source/z.txt", b"text");
    write(
        home,
        "linked-source/inside/SKILL.md",
        b"nested entry is an asset",
    );
    let external = write(home, "external/hidden/SKILL.md", b"not attached");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&external, home.join("linked-source/outside.md")).unwrap();
    link_dir(
        &home.join("linked-source/outside"),
        external.parent().unwrap(),
    );
    link_dir(
        &home.join("linked-source/inside/loop"),
        entry.parent().unwrap(),
    );
    link_dir(
        &home.join("linked-source/alias"),
        &home.join("linked-source/inside"),
    );
    link_dir(&home.join(".agents/skills/skip"), &home.join("external"));
    assert!(deliver("hidden").is_none());
    assert!(deliver("inside").is_none());
    let (manifest, files) = deliver("packet").unwrap();
    assert_eq!(
        manifest,
        concat!(
            r#"<skill name="packet"><file path="SKILL.md"/>"#,
            r#"<file path="A &amp; &apos;B&apos;/bytes.bin"/>"#,
            r#"<file path="alias/SKILL.md"/><file path="inside/SKILL.md"/>"#,
            r#"<file path="z.txt"/></skill>"#,
        )
    );
    let paths = files
        .iter()
        .map(|(path, bytes)| {
            let root = path
                .ancestors()
                .find(|path| path.file_name().is_some_and(|name| name == "packet"))
                .unwrap();
            (linked.join(path.strip_prefix(root).unwrap()), bytes.clone())
        })
        .collect::<Vec<_>>();
    assert_eq!(
        paths,
        [
            (linked.join("SKILL.md"), b"edited".to_vec()),
            (linked.join("A & 'B'/bytes.bin"), vec![0, 255, 1]),
            (
                linked.join("alias/SKILL.md"),
                b"nested entry is an asset".to_vec()
            ),
            (
                linked.join("inside/SKILL.md"),
                b"nested entry is an asset".to_vec()
            ),
            (linked.join("z.txt"), b"text".to_vec()),
        ]
    );

    std::fs::rename(&linked, linked.with_file_name("renamed")).unwrap();
    assert_single(deliver("packet"), "packet", b"codex");
    assert_eq!(deliver("renamed").unwrap().1[0].1, b"edited");
    write(home, ".pi/agent/skill/pi-only/SKILL.md", b"pi");
    write(home, ".opencode/skills/pi-only/SKILL.md", b"opencode");
    assert_single(deliver("pi-only"), "pi-only", b"pi");
    write(home, ".claude/unrelated/ignored/SKILL.md", b"not searched");
    assert!(deliver("ignored").is_none());
    write(
        home,
        "collection-probe/hidden-from-collection/SKILL.md",
        b"not searched",
    );
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    link_dir(&home.join(".claude/skill"), &home.join("collection-probe"));
    assert!(deliver("hidden-from-collection").is_none());
}

fn assert_single(delivery: Option<Delivery>, name: &str, bytes: &[u8]) {
    let (manifest, files) = delivery.expect("installed skill");
    assert_eq!(
        manifest,
        format!(r#"<skill name="{name}"><file path="SKILL.md"/></skill>"#)
    );
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].0.file_name().unwrap(), "SKILL.md");
    assert_eq!(files[0].1, bytes);
}

#[cfg(unix)]
fn link_dir(link: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn link_dir(link: &Path, target: &Path) {
    use std::os::windows::process::CommandExt;

    let output = std::process::Command::new("cmd.exe")
        .args(["/D", "/V:OFF", "/C"])
        .raw_arg(r#"mklink /J "%CLIPARCEL_TEST_LINK%" "%CLIPARCEL_TEST_TARGET%""#)
        .env(
            "CLIPARCEL_TEST_LINK",
            link.components().collect::<PathBuf>(),
        )
        .env(
            "CLIPARCEL_TEST_TARGET",
            target.components().collect::<PathBuf>(),
        )
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
}
