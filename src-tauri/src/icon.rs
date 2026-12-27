//! Reads the icon of a program.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, PrivateExtractIconsW, ICONINFO,
};

pub const SIZE: usize = 64;

/// `SIZE` by `SIZE` pixels, 4 bytes each: red, green, blue, alpha.
pub fn of_program(exe: &Path) -> Option<Vec<u8>> {
    let mut path = [0u16; 260];
    let wide: Vec<u16> = exe.as_os_str().encode_wide().collect();
    path.get_mut(..wide.len()).filter(|p| p.len() < 260)?.copy_from_slice(&wide);

    // SAFETY: every handle is checked before use and released once. `pixels` holds the
    // SIZE x SIZE 32-bit image that `info` describes.
    unsafe {
        let mut icon = null_mut();
        let size = SIZE as i32;
        let found = PrivateExtractIconsW(path.as_ptr(), 0, size, size, &mut icon, null_mut(), 1, 0);
        if found != 1 || icon.is_null() {
            return None;
        }
        let mut parts: ICONINFO = std::mem::zeroed();
        let has_parts = GetIconInfo(icon, &mut parts) != 0;
        DestroyIcon(icon);
        if !has_parts {
            return None;
        }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size, // Top row first.
            biPlanes: 1,
            biBitCount: 32,
            ..std::mem::zeroed()
        };
        let mut pixels = vec![0u8; SIZE * SIZE * 4];
        let screen = GetDC(null_mut());
        let rows = GetDIBits(
            screen,
            parts.hbmColor,
            0,
            SIZE as u32,
            pixels.as_mut_ptr().cast(),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), screen);
        DeleteObject(parts.hbmColor);
        DeleteObject(parts.hbmMask);
        // Very old icons have no alpha channel and would be invisible.
        if rows != size || pixels.chunks(4).all(|p| p[3] == 0) {
            return None;
        }
        pixels.chunks_mut(4).for_each(|p| p.swap(0, 2));
        Some(pixels)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_an_icon() {
        let icon = super::of_program(r"C:\Windows\explorer.exe".as_ref()).unwrap();
        assert_eq!(icon.len(), 64 * 64 * 4);
        assert!(super::of_program(r"C:\nope.exe".as_ref()).is_none());
    }
}
