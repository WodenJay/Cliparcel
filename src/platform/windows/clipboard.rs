use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::{DataExchange::*, Memory::*, Ole::*};

pub(super) const TEXT: u32 = CF_UNICODETEXT.0 as u32;
pub(super) const FILES: u32 = CF_HDROP.0 as u32;

pub(super) struct Data {
    pub(super) format: u32,
    handle: HANDLE,
}

impl Data {
    fn allocate(format: u32, header: &[u32], data: impl Iterator<Item = u16>) -> Option<Self> {
        let data: Vec<_> = data.collect();
        unsafe {
            let size = std::mem::size_of_val(header) + std::mem::size_of_val(data.as_slice());
            let memory = GlobalAlloc(GMEM_MOVEABLE, size).ok()?;
            let result = Self {
                format,
                handle: HANDLE(memory.0),
            };
            let dest = GlobalLock(memory).cast::<u32>();
            if dest.is_null() {
                return None;
            }
            dest.copy_from_nonoverlapping(header.as_ptr(), header.len());
            dest.add(header.len())
                .cast::<u16>()
                .copy_from_nonoverlapping(data.as_ptr(), data.len());
            let _ = GlobalUnlock(memory);
            Some(result)
        }
    }

    pub(super) fn text(text: &str) -> Option<Self> {
        Self::allocate(TEXT, &[], text.encode_utf16().chain([0]))
    }

    pub(super) fn files(paths: &[PathBuf]) -> Option<Self> {
        // DROPFILES: byte offset, x, y, nonclient, Unicode; then a double-NUL path list.
        Self::allocate(
            FILES,
            &[20, 0, 0, 0, 1],
            paths
                .iter()
                .flat_map(|path| path.as_os_str().encode_wide().chain([0]))
                .chain([0]),
        )
    }

    pub(super) fn render(&mut self) -> bool {
        if self.handle.is_invalid()
            || unsafe { SetClipboardData(self.format, self.handle) }.is_err()
        {
            return false;
        }
        self.handle = HANDLE::default(); // Windows owns the object now.
        true
    }
}

impl Drop for Data {
    fn drop(&mut self) {
        if self.handle.is_invalid() {
            return;
        }
        unsafe {
            match CLIPBOARD_FORMAT(self.format as u16) {
                CF_BITMAP | CF_DSPBITMAP | CF_PALETTE => {
                    let _ = DeleteObject(HGDIOBJ(self.handle.0));
                }
                CF_ENHMETAFILE | CF_DSPENHMETAFILE => {
                    let _ = DeleteEnhMetaFile(HENHMETAFILE(self.handle.0));
                }
                CF_METAFILEPICT | CF_DSPMETAFILEPICT => {
                    let memory = HGLOBAL(self.handle.0);
                    if let Some(pict) = GlobalLock(memory).cast::<METAFILEPICT>().as_ref() {
                        let _ = DeleteMetaFile(pict.hMF);
                        let _ = GlobalUnlock(memory);
                    }
                    let _ = GlobalFree(memory);
                }
                _ => {
                    let _ = GlobalFree(HGLOBAL(self.handle.0));
                }
            }
        }
    }
}

pub(super) struct Clipboard;
impl Clipboard {
    pub(super) fn open(window: HWND) -> Option<Self> {
        unsafe { OpenClipboard(window) }.ok()?;
        Some(Self)
    }

    pub(super) fn snapshot(&self) -> Option<Vec<Data>> {
        let mut saved = Vec::new();
        let mut format = 0;
        unsafe {
            loop {
                SetLastError(WIN32_ERROR(0));
                format = EnumClipboardFormats(format);
                if format == 0 {
                    return (GetLastError().0 == 0).then_some(saved);
                }
                // Owner display and private formats have no transferable handle contract.
                if format == CF_OWNERDISPLAY.0 as u32 || (0x0200..=0x03ff).contains(&format) {
                    return None;
                }
                let source = GetClipboardData(format).ok()?;
                // Display formats use the same handle representation as their standard counterparts.
                let kind = match CLIPBOARD_FORMAT(format as u16) {
                    CF_DSPBITMAP => CF_BITMAP,
                    CF_DSPMETAFILEPICT => CF_METAFILEPICT,
                    CF_DSPENHMETAFILE => CF_ENHMETAFILE,
                    kind => kind,
                };
                let handle = OleDuplicateData(source, kind, GMEM_MOVEABLE);
                if handle.is_invalid() {
                    return None;
                }
                saved.push(Data { format, handle });
            }
        }
    }

    pub(super) fn publish_delayed(&self, format: u32) -> bool {
        unsafe {
            let excluded = RegisterClipboardFormatW(windows::core::w!(
                "ExcludeClipboardContentFromMonitorProcessing"
            ));
            let Some(mut marker) =
                Data::allocate(excluded, &[1], std::iter::empty()).filter(|_| excluded != 0)
            else {
                return false;
            };
            if EmptyClipboard().is_err() || !marker.render() {
                return false;
            }
            // Successful registration of delayed data also returns a NULL handle.
            let _ = SetClipboardData(format, HANDLE::default());
            IsClipboardFormatAvailable(format).is_ok()
        }
    }

    pub(super) fn restore(&self, saved: &mut [Data]) {
        unsafe {
            if EmptyClipboard().is_ok() {
                for data in saved {
                    data.render();
                }
            }
        }
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        let _ = unsafe { CloseClipboard() };
    }
}
