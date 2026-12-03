use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::*;
use windows::Win32::System::{Registry::*, Threading::*};
use windows::core::{PCWSTR, w};

use super::{Handle, Result};

const RUN: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Run");
const ENTRY: PCWSTR = w!("Cliparcel");
const PREF: PCWSTR = w!(r"Software\Cliparcel");
const DISABLED: PCWSTR = w!("AutostartDisabled");

fn exists(key: PCWSTR, name: PCWSTR, kind: REG_ROUTINE_FLAGS) -> Result<bool> {
    let mut size = 0;
    match unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            name,
            kind,
            None,
            None,
            Some(&mut size),
        )
    } {
        ERROR_FILE_NOT_FOUND => Ok(false),
        status => Ok(status.ok().map(|()| true)?),
    }
}

fn delete(key: PCWSTR, name: PCWSTR) -> Result<()> {
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        status => Ok(status.ok()?),
    }
}

fn register() -> Result<()> {
    let executable = std::env::current_exe()?;
    let command: Vec<u16> = [b'"' as u16]
        .into_iter()
        .chain(executable.as_os_str().encode_wide())
        .chain("\" start\0".encode_utf16())
        .collect();
    if command.len() > 261 {
        return Err("The executable path is too long for Windows login startup.".into());
    }
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN,
            ENTRY,
            REG_SZ.0,
            Some(command.as_ptr().cast()),
            size_of_val(command.as_slice()) as u32,
        )
        .ok()?;
    }
    Ok(())
}

// Order first-start initialization and explicit changes across CLI and tray processes.
fn update(action: impl FnOnce() -> Result<()>) -> Result<()> {
    let mutex = Handle(unsafe { CreateMutexW(None, false, w!(r"Local\Cliparcel.Autostart"))? });
    match unsafe { WaitForSingleObject(mutex.0, super::TIMEOUT_MS) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => {
            let result = action();
            unsafe { ReleaseMutex(mutex.0)? };
            result
        }
        _ => Err("Could not lock the Cliparcel login startup preference.".into()),
    }
}

pub(super) fn initialize() -> Result<()> {
    update(|| {
        if exists(PREF, DISABLED, RRF_RT_REG_DWORD)? {
            delete(RUN, ENTRY)
        } else {
            register()
        }
    })
}

pub(super) fn enabled() -> Result<bool> {
    exists(RUN, ENTRY, RRF_RT_REG_SZ)
}

fn set_enabled(enabled: bool) -> Result<()> {
    if enabled {
        register()?;
        delete(PREF, DISABLED)
    } else {
        let disabled = 1u32;
        unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                PREF,
                DISABLED,
                REG_DWORD.0,
                Some((&raw const disabled).cast()),
                size_of::<u32>() as u32,
            )
            .ok()?;
        }
        delete(RUN, ENTRY)
    }
}

pub(super) fn set(enabled: bool) -> Result<()> {
    update(|| set_enabled(enabled))
}

pub(super) fn toggle() -> Result<()> {
    update(|| set_enabled(!enabled()?))
}
