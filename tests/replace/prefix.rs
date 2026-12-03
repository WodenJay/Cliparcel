use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_LEFT};

use super::{Paste, Receiver};

fn install(home: &Path, root: &str, name: &str) -> PathBuf {
    let entry = home.join(format!("{root}/skills/{name}/SKILL.md"));
    std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
    std::fs::write(&entry, name).unwrap();
    entry
}

pub(super) fn verify(home: &Path, receiver: &Receiver) {
    let tabs = receiver.tabs();
    receiver.seed("prior", 42);
    receiver.reset_before("请用");
    receiver.type_text(":rex");
    receiver.keys(&[VK_BACK]);
    receiver.type_text("v");
    receiver.wait(|| receiver.text() == "请用:revRIGHT");
    receiver.tab();
    receiver.wait(|| receiver.text() == "请用:reviewRIGHT");
    assert_eq!(receiver.selection(), (9, 9));
    assert_eq!(receiver.tabs(), tabs);
    assert!(receiver.pastes().is_empty());
    assert_eq!(receiver.clipboard_text().as_deref(), Some("prior"));

    install(home, ".codex", "reviewer");
    install(home, ".codex", "review");
    receiver.tab();
    receiver.wait(|| receiver.pastes().len() == 2);
    let manifest = r#"<skill name="review"><file path="SKILL.md"/></skill>"#;
    assert_eq!(receiver.text(), format!("请用{manifest}RIGHT"));
    let caret = 2 + manifest.len() as u32;
    assert_eq!(receiver.selection(), (caret, caret));
    let pastes = receiver.pastes();
    let [Paste::Text(text, None), Paste::Files(files)] = pastes.as_slice() else {
        panic!("expected manifest and files: {pastes:?}");
    };
    assert_eq!(text, manifest);
    let [(path, bytes)] = files.as_slice() else {
        panic!("expected SKILL.md");
    };
    assert!(path.ends_with("review/SKILL.md"));
    assert_eq!(bytes, b"# Original review\n");
    receiver.wait(|| receiver.clipboard_text().as_deref() == Some("prior"));

    install(home, ".claude", "revised");
    receiver.reset();
    receiver.type_text(":rev");
    receiver.wait(|| receiver.text() == "left:revRIGHT");
    receiver.tab();
    receiver.wait(|| receiver.text() == "left:reviRIGHT");
    receiver.tab();
    observe_unchanged(receiver);
    assert_eq!(receiver.text(), "left:reviRIGHT");
    assert_eq!(receiver.selection(), (9, 9));
    assert_eq!(receiver.tabs(), tabs);
    assert!(receiver.pastes().is_empty());
    receiver.shift_tab();
    receiver.wait(|| receiver.tabs() == tabs + 1);

    receiver.reset();
    receiver.type_text(":");
    receiver.tab();
    receiver.wait(|| receiver.tabs() == tabs + 2);
    assert_eq!(receiver.text(), "left:RIGHT");
    assert_eq!(receiver.selection(), (5, 5));

    receiver.reset();
    receiver.type_text(":review");
    receiver.keys(&[VK_LEFT]);
    receiver.wait(|| receiver.selection() == (10, 10));
    receiver.tab();
    receiver.wait(|| receiver.tabs() == tabs + 3);
    assert_eq!(receiver.text(), "left:reviewRIGHT");
    assert_eq!(receiver.selection(), (10, 10));
    assert!(receiver.pastes().is_empty());

    receiver.reset();
    receiver.type_text(":review");
    receiver.paste();
    receiver.wait(|| receiver.text() == "left:reviewpriorRIGHT");
    receiver.tab();
    receiver.wait(|| receiver.tabs() == tabs + 4);
    assert_eq!(receiver.selection(), (16, 16));
    assert_eq!(receiver.pastes(), [Paste::Text("prior".into(), Some(42))]);
    assert_eq!(receiver.submissions(), 0);
}

fn observe_unchanged(receiver: &Receiver) {
    let deadline = Instant::now() + Duration::from_millis(150);
    receiver.wait(|| Instant::now() >= deadline);
}
