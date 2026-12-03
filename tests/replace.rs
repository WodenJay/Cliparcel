#![cfg(windows)]

use std::path::PathBuf;
use std::process::Command;

use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;
use windows::core::w;

#[derive(Clone, Debug, PartialEq)]
enum Paste {
    Text(String, Option<u32>),
    Files(Vec<(PathBuf, Vec<u8>)>),
    Unreadable,
}

#[path = "replace/receiver.rs"]
mod receiver;
use receiver::Receiver;

struct Fixture(PathBuf);
impl Fixture {
    fn cli(&self, command: &str) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_cliparcel"))
            .arg(command)
            .env("USERPROFILE", &self.0)
            .env("APPDATA", &self.0)
            .env("LOCALAPPDATA", &self.0)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.cli("stop");
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires a disposable interactive Windows account/session with an isolated clipboard"]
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

    let home = std::env::temp_dir().join(format!("cliparcel-acceptance-{}", std::process::id()));
    std::fs::create_dir(&home).unwrap();
    let fixture = Fixture(home);
    let entry = fixture.0.join(".agents/skills/review/SKILL.md");
    let original = b"# Original review\n";
    std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
    std::fs::write(&entry, original).unwrap();
    assert_eq!(fixture.cli("start").trim(), "Started Cliparcel.");
    let receiver = Receiver::open();
    receiver.seed("prior", 0x1020_3040);

    receiver.type_text(":unknown");
    receiver.tab();
    receiver.wait(|| receiver.tabs() == 1);
    assert_eq!(receiver.text(), "left:unknownRIGHT");
    receiver.reset();

    let manifest = r#"<skill name="review"><file path="SKILL.md"/></skill>"#;
    receiver.type_text(":review");
    receiver.wait(|| receiver.text() == "left:reviewRIGHT");
    receiver.tab();
    receiver.wait(|| receiver.pastes().len() == 2);
    assert_eq!(
        receiver.pastes(),
        [
            Paste::Text(manifest.into(), None),
            Paste::Files(vec![(entry, original.to_vec())])
        ]
    );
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
