use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::*;
use windows::Win32::System::{DataExchange::CountClipboardFormats, Registry::*, Threading::*};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{VK_TAB, VK_X},
    WindowsAndMessaging::FindWindowW,
};
use windows::core::{HSTRING, w};

#[path = "../../src/main.rs"]
pub(super) mod app;

const SANDBOX: &str = "CLIPARCEL_REPLACE_TEST_REGISTRY";

#[derive(Clone, Debug, PartialEq)]
enum Paste {
    Text(String, Option<u32>),
    Files(Vec<(PathBuf, Vec<u8>)>),
    Unreadable,
}

#[path = "receiver.rs"]
mod receiver;
use receiver::Receiver;

#[path = "prefix.rs"]
mod prefix;

struct Fixture {
    home: PathBuf,
    registry: HSTRING,
}

pub(super) fn main() -> ExitCode {
    if let Ok(path) = std::env::var(SANDBOX) {
        let mut key = HKEY::default();
        unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                &HSTRING::from(path),
                0,
                KEY_ALL_ACCESS,
                &mut key,
            )
            .ok()
            .unwrap();
            RegOverridePredefKey(HKEY_CURRENT_USER, key).ok().unwrap();
        }
        let exit = app::main();
        unsafe {
            RegOverridePredefKey(HKEY_CURRENT_USER, HKEY::default())
                .ok()
                .unwrap();
            RegCloseKey(key).ok().unwrap();
        }
        return exit;
    }
    super::discover::portable();
    if std::env::args().any(|arg| arg == "--ignored" || arg == "--include-ignored") {
        exact_name_delivers_inline_and_restores_clipboard();
        println!("desktop_replace passed");
    } else {
        println!("desktop_replace skipped: requires an isolated interactive desktop");
    }
    ExitCode::SUCCESS
}
impl Fixture {
    fn cli(&self, command: &str) -> String {
        let output = Command::new(std::env::current_exe().unwrap())
            .arg(command)
            .env(SANDBOX, self.registry.to_os_string())
            .env("USERPROFILE", &self.home)
            .env("APPDATA", &self.home)
            .env("LOCALAPPDATA", &self.home)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.cli("stop");
        unsafe {
            RegDeleteTreeW(HKEY_CURRENT_USER, &self.registry)
                .ok()
                .unwrap()
        };
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn exact_name_delivers_inline_and_restores_clipboard() {
    // Opt-in is only for a disposable account on an isolated interactive desktop,
    // including independent HKCU and no clipboard sharing with the host.
    assert_eq!(
        std::env::var("CLIPARCEL_ISOLATED_ACCEPTANCE").as_deref(),
        Ok("1")
    );
    let mutex =
        unsafe { CreateMutexW(None, false, w!(r"Local\Cliparcel.Desktop.Acceptance")).unwrap() };
    let _lock = DesktopLock(mutex);
    assert_eq!(unsafe { WaitForSingleObject(mutex, 0) }, WAIT_OBJECT_0);
    assert!(unsafe { FindWindowW(w!("Cliparcel.Tray.Window"), w!("Cliparcel")) }.is_err());
    assert_eq!(
        unsafe { CountClipboardFormats() },
        0,
        "the isolated clipboard must start empty"
    );

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!("CliparcelReplaceAcceptance-{}-{nonce}", std::process::id());
    let home = std::env::temp_dir().join(&name);
    std::fs::create_dir(&home).unwrap();
    let registry = HSTRING::from(format!(r"Software\{name}"));
    unsafe {
        let mut key = HKEY::default();
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            &registry,
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_ALL_ACCESS,
            None,
            &mut key,
            None,
        )
        .ok()
        .unwrap();
        RegCloseKey(key).ok().unwrap();
    }
    let fixture = Fixture { home, registry };
    let entry = fixture.home.join(".agents/skills/review/SKILL.md");
    let original = b"# Original review\n";
    std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
    std::fs::write(&entry, original).unwrap();
    assert_eq!(fixture.cli("start").trim(), "Started Cliparcel.");
    let receiver = Receiver::open();
    receiver.seed("prior", 0x1020_3040);

    receiver.type_text(":unknown");
    receiver.keys(&[VK_TAB, VK_X]);
    receiver.wait(|| receiver.tabs() == 1 && receiver.text() == "left:unknownxRIGHT");
    receiver.reset();

    let manifest = r#"<skill name="review"><file path="SKILL.md"/></skill>"#;
    receiver.type_text(":review");
    receiver.wait(|| receiver.text() == "left:reviewRIGHT");
    receiver.anonymous_paste(true, Duration::from_millis(2300));
    receiver.tab();
    receiver.wait(|| receiver.pastes().len() == 2);
    receiver.anonymous_paste(false, Duration::ZERO);
    let pastes = receiver.pastes();
    let [Paste::Text(text, None), Paste::Files(files)] = pastes.as_slice() else {
        panic!("expected manifest followed by files: {pastes:?}");
    };
    assert_eq!(text, manifest);
    let [(path, bytes)] = files.as_slice() else {
        panic!("expected SKILL.md");
    };
    assert!(path.ends_with("review/SKILL.md"));
    assert_eq!(bytes, original);
    assert_eq!(receiver.text(), format!("left{manifest}RIGHT"));
    assert_eq!(
        receiver.selection(),
        (4 + manifest.len() as u32, 4 + manifest.len() as u32)
    );
    assert_eq!(receiver.tabs(), 1);
    assert_eq!(receiver.submissions(), 0);
    receiver.wait(|| receiver.clipboard_text().as_deref() == Some("prior"));
    receiver.paste();
    receiver.wait(|| receiver.pastes().len() == 3);
    assert_eq!(
        receiver.pastes().pop(),
        Some(Paste::Text("prior".into(), Some(0x1020_3040)))
    );

    receiver.reset();
    receiver.replace_clipboard_during_next_paste();
    receiver.type_text(":review");
    receiver.wait(|| receiver.text() == "left:reviewRIGHT");
    receiver.tab();
    receiver.wait(|| receiver.pastes().len() == 1);
    assert_eq!(receiver.clipboard_text().as_deref(), Some("newer"));
    receiver.paste();
    receiver.wait(|| receiver.pastes().len() == 2);
    assert_eq!(
        receiver.pastes().pop(),
        Some(Paste::Text("newer".into(), Some(7)))
    );
    assert_eq!(receiver.submissions(), 0);

    receiver.reset();
    receiver.seed_unrenderable_format();
    receiver.type_text(":review");
    receiver.wait(|| receiver.text() == "left:reviewRIGHT");
    receiver.tab();
    receiver.wait(|| {
        receiver.snapshot_attempted() && receiver.clipboard_text().as_deref() == Some("untouched")
    });
    assert_eq!(receiver.text(), "left:reviewRIGHT");
    assert_eq!(receiver.selection(), (11, 11));
    assert!(receiver.pastes().is_empty());

    receiver.reset();
    receiver.move_caret_during_snapshot();
    receiver.type_text(":review");
    receiver.wait(|| receiver.text() == "left:reviewRIGHT");
    receiver.tab();
    receiver.wait(|| receiver.snapshot_attempted() && receiver.selection() == (0, 0));
    let until = Instant::now() + Duration::from_millis(300);
    receiver.wait(|| Instant::now() >= until);
    assert_eq!(receiver.text(), "left:reviewRIGHT");
    assert!(receiver.pastes().is_empty());
    assert_eq!(receiver.clipboard_text().as_deref(), Some("untouched"));

    prefix::verify(&fixture.home, &receiver);

    receiver.seed("prior", 0x1020_3040);
    super::discover::exercise(&fixture.home, |name| {
        receiver.reset();
        let tabs = receiver.tabs();
        let typed = format!("left:{name}RIGHT");
        receiver.type_text(&format!(":{name}"));
        receiver.wait(|| receiver.text() == typed);
        receiver.tab();
        receiver.wait(|| receiver.tabs() > tabs || receiver.pastes().len() == 2);
        match receiver.pastes().as_slice() {
            [] => {
                assert_eq!(receiver.text(), typed);
                None
            }
            [Paste::Text(manifest, None), Paste::Files(files)] => {
                receiver.wait(|| receiver.clipboard_text().as_deref() == Some("prior"));
                Some((manifest.clone(), files.clone()))
            }
            pastes => panic!("unexpected delivery: {pastes:?}"),
        }
    });
    configured_delivery(&fixture, &receiver);
    assert_eq!(receiver.submissions(), 0);
}

fn configured_delivery(fixture: &Fixture, receiver: &Receiver) {
    super::discover::archive_fixture(&fixture.home.join(".agents/skills/review"));
    let config = fixture.home.join(".cliparcel/config.toml");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let replace_review = || {
        receiver.reset();
        receiver.type_text(":review");
        receiver.wait(|| receiver.text() == "left:reviewRIGHT");
        receiver.tab();
    };

    std::fs::write(&config, "[skills.review]\nmode = 'zip'\n").unwrap();
    replace_review();
    receiver.wait(|| !receiver.pastes().is_empty());
    let pastes = receiver.pastes();
    let [Paste::Files(files)] = pastes.as_slice() else {
        panic!("expected one file paste, got {:?}", receiver.pastes());
    };
    let [(path, bytes)] = files.as_slice() else {
        panic!("expected one archive attachment");
    };
    assert_eq!(path.file_name().unwrap(), "review.zip");
    super::discover::check_archive(bytes);
    assert_eq!(receiver.text(), "leftRIGHT");
    assert_eq!(receiver.selection(), (4, 4));
    receiver.wait(|| receiver.clipboard_text().as_deref() == Some("prior"));
    assert_eq!(std::fs::read(path).unwrap(), *bytes);
    receiver.paste();
    receiver.wait(|| receiver.pastes().len() == 2);
    assert_eq!(
        receiver.pastes().pop(),
        Some(Paste::Text("prior".into(), Some(0x1020_3040)))
    );
    let until = Instant::now() + Duration::from_millis(2300);
    receiver.wait(|| Instant::now() >= until);
    assert_eq!(std::fs::read(path).unwrap(), *bytes);
    fixture.cli("stop");
    assert!(!path.exists());
    fixture.cli("start");

    std::fs::write(
        &config,
        "default_mode = 'zip'\n[skills.review]\nmode = 'inline'\n",
    )
    .unwrap();
    replace_review();
    receiver.wait(|| receiver.pastes().len() == 2);
    assert!(
        matches!(receiver.pastes().as_slice(), [Paste::Text(_, None), Paste::Files(files)] if files.len() == 2)
    );
    receiver.wait(|| receiver.clipboard_text().as_deref() == Some("prior"));

    std::fs::write(&config, "default_mode = 'typo'\n").unwrap();
    let tabs = receiver.tabs();
    replace_review();
    receiver.wait(|| receiver.capsule().is_some());
    assert_eq!(
        receiver.capsule().as_deref(),
        Some("Invalid Cliparcel configuration. Check config.toml.")
    );
    assert_eq!(receiver.text(), "left:reviewRIGHT");
    assert_eq!(receiver.selection(), (11, 11));
    assert_eq!(receiver.tabs(), tabs);
    assert!(receiver.pastes().is_empty());
    receiver.type_text("x");
    receiver.wait(|| receiver.text() == "left:reviewxRIGHT");
    assert!(receiver.capsule().is_some());
    receiver.wait(|| receiver.capsule().is_none());
    receiver.paste();
    receiver.wait(|| !receiver.pastes().is_empty());
    assert_eq!(
        receiver.pastes(),
        [Paste::Text("prior".into(), Some(0x1020_3040))]
    );

    std::fs::write(&config, "default_mode = 'zip'\n").unwrap();
    // A real sharing violation prevents reading SKILL.md during ZIP preparation.
    let locked = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(fixture.home.join(".agents/skills/review/SKILL.md"))
        .unwrap();
    replace_review();
    verify_zip_failure(receiver);
    assert_eq!(receiver.clipboard_text().as_deref(), Some("prior"));
    drop(locked);

    // The archive can be prepared, but the local paste cannot start safely.
    receiver.seed_unrenderable_format();
    replace_review();
    verify_zip_failure(receiver);
    assert_eq!(receiver.clipboard_text().as_deref(), Some("untouched"));

    receiver.seed("prior", 0x1020_3040);
    receiver.ignore_next_paste();
    replace_review();
    receiver.wait(|| receiver.ignored_paste());
    assert_eq!(receiver.text(), "leftRIGHT");
    let check = || {
        assert_eq!(receiver.capsule(), None);
        assert!(receiver.pastes().is_empty());
    };
    receiver.wait(|| {
        check();
        receiver.clipboard_text().as_deref() == Some("prior")
    });
    receiver.type_text("x");
    receiver.wait(|| receiver.text() == "leftxRIGHT");
    let until = Instant::now() + Duration::from_millis(300);
    receiver.wait(|| {
        check();
        Instant::now() >= until
    });
}

fn verify_zip_failure(receiver: &Receiver) {
    receiver.wait(|| receiver.capsule().is_some());
    assert_eq!(receiver.capsule().as_deref(), Some("Can't past .zip"));
    assert_eq!(receiver.text(), "left:reviewRIGHT");
    assert!(receiver.pastes().is_empty());
    receiver.type_text("x");
    receiver.wait(|| receiver.text() == "left:reviewxRIGHT");
    assert!(receiver.capsule().is_some());
    receiver.wait(|| receiver.capsule().is_none());
}

struct DesktopLock(HANDLE);
impl Drop for DesktopLock {
    fn drop(&mut self) {
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}
