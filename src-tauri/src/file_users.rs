//! Asks Windows which processes have a file open.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null;
use windows_sys::Wdk::Storage::FileSystem::{
    FileProcessIdsUsingFileInformation, NtQueryInformationFile,
};
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, STATUS_INFO_LENGTH_MISMATCH};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;

/// Room for the count and this many process IDs, each the size of a pointer.
const FIRST_SIZE: usize = 256;
const LAST_SIZE: usize = 65_536;

/// PIDs of the processes that use `file`. `None` when Windows does not say.
///
/// This also sees processes of other users, but takes milliseconds for each file.
pub fn users_of(file: &Path) -> Option<Vec<u32>> {
    let wide = extended(file);
    // Reading attributes is allowed even when another process opened the file exclusively.
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            null(),
            OPEN_EXISTING,
            FILE_FLAG_OPEN_REPARSE_POINT,
            std::ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut buffer = vec![0usize; FIRST_SIZE];
    let status = loop {
        // SAFETY: IO_STATUS_BLOCK is plain data, and `buffer` has the length that is passed.
        let status = unsafe {
            let mut io: IO_STATUS_BLOCK = std::mem::zeroed();
            NtQueryInformationFile(
                handle,
                &mut io,
                buffer.as_mut_ptr().cast(),
                size_of_val(buffer.as_slice()) as u32,
                FileProcessIdsUsingFileInformation,
            )
        };
        if status != STATUS_INFO_LENGTH_MISMATCH || buffer.len() >= LAST_SIZE {
            break status;
        }
        buffer.resize(buffer.len() * 4, 0);
    };
    // SAFETY: the handle is open and closed once.
    unsafe { CloseHandle(handle) };
    if status < 0 {
        return None;
    }
    // The count is a 32-bit number, padded to the size of a pointer.
    let count = buffer[0] as u32 as usize;
    Some(buffer[1..].iter().take(count).map(|pid| *pid as u32).collect())
}

/// The `\\?\` form, which also works for paths longer than 260 characters.
fn extended(path: &Path) -> Vec<u16> {
    let wide = path.as_os_str().encode_wide();
    let text = path.to_string_lossy();
    if text.starts_with(r"\\?\") || text.starts_with(r"\\.\") {
        wide.chain([0]).collect()
    } else if text.starts_with(r"\\") {
        r"\\?\UNC".encode_utf16().chain(wide.skip(1)).chain([0]).collect()
    } else {
        r"\\?\".encode_utf16().chain(wide).chain([0]).collect()
    }
}
