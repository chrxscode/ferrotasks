//! Programmsymbole wie im Windows Explorer, übernommen aus FerroFiles.

use std::ffi::c_void;
use std::path::Path;

use eframe::egui::ColorImage;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP, HGDIOBJ,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_NORMAL
};
use windows::Win32::UI::Shell::{
    SHFILEINFOW, SHGFI_FLAGS, SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
use windows::core::HSTRING;

pub fn shell_icon(path: &Path) -> Option<ColorImage> {
    let h = HSTRING::from(path.as_os_str());
    let mut info = SHFILEINFOW::default();
    let flags = SHGFI_FLAGS(SHGFI_ICON.0 | SHGFI_LARGEICON.0);
    let ok = unsafe { SHGetFileInfoW(&h, FILE_ATTRIBUTE_NORMAL, Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, flags) };
    if ok == 0 || info.hIcon.is_invalid() {
        return None;
    }
    let img = unsafe { hicon_to_image(info.hIcon) };
    unsafe {
        let _ = DestroyIcon(info.hIcon);
    }
    img
}

unsafe fn bitmap_bits(hbm: HBITMAP, w: i32, h: i32) -> Option<Vec<u8>> {
    unsafe {
        let dc = CreateCompatibleDC(None);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // von oben nach unten
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(dc, hbm, 0, h as u32, Some(buf.as_mut_ptr() as *mut c_void), &mut bmi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        (lines > 0).then_some(buf)
    }
}

unsafe fn hicon_to_image(hicon: HICON) -> Option<ColorImage> {
    unsafe {
        let mut ii = ICONINFO::default();
        GetIconInfo(hicon, &mut ii).ok()?;
        let cleanup = |ii: &ICONINFO| {
            if !ii.hbmColor.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(ii.hbmColor.0));
            }
            if !ii.hbmMask.is_invalid() {
                let _ = DeleteObject(HGDIOBJ(ii.hbmMask.0));
            }
        };
        if ii.hbmColor.is_invalid() {
            cleanup(&ii);
            return None;
        }
        let mut bm = BITMAP::default();
        GetObjectW(HGDIOBJ(ii.hbmColor.0), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut BITMAP as *mut c_void));
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        if w <= 0 || h <= 0 {
            cleanup(&ii);
            return None;
        }
        let Some(mut px) = bitmap_bits(ii.hbmColor, w, h) else {
            cleanup(&ii);
            return None;
        };
        // Ältere Symbole ohne Alphakanal: Transparenz aus der Maske nehmen.
        let has_alpha = px.chunks_exact(4).any(|c| c[3] != 0);
        if !has_alpha {
            if let Some(mask) = bitmap_bits(ii.hbmMask, w, h) {
                for (c, m) in px.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                    c[3] = if m[0] == 0 { 255 } else { 0 };
                }
            } else {
                px.chunks_exact_mut(4).for_each(|c| c[3] = 255);
            }
        }
        cleanup(&ii);
        // BGRA -> RGBA
        for c in px.chunks_exact_mut(4) {
            c.swap(0, 2);
        }
        Some(ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px))
    }
}
