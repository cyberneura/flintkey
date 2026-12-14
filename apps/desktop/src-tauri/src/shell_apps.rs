//! The Windows shell's Apps folder (what `shell:AppsFolder` shows in Explorer): its items, and their icons. Which of
//! the items are apps is decided in [`flintkey_core::apps::from_shell`].

use flintkey_core::apps::ShellItem;
use windows::Win32::Foundation::{PROPERTYKEY, SIZE};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, GetObjectW, HBITMAP,
    ReleaseDC,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::Win32::UI::Shell::{
    BHID_EnumItems, IEnumShellItems, IShellItem, IShellItem2, IShellItemImageFactory, SHCreateItemFromParsingName,
    SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING, SIIGBF_ICONONLY, SIIGBF_SCALEUP,
};
use windows::core::{GUID, HSTRING, Interface, PWSTR, Result};

/// `System.Link.TargetParsingPath`.
const LINK_TARGET: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
    pid: 2,
};
/// Drawn at 2× the size the page shows it, for high-DPI displays.
const PIXELS: i32 = 64;

/// COM for the current thread, for as long as this lives. It must outlive every COM object used with it.
struct Com(bool);

impl Com {
    fn start() -> Self {
        // SAFETY: balanced by `CoUninitialize` in `drop`. It fails on a thread that has COM in another mode, which
        // works too but must not be balanced.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful call in `start`, on the same thread (`Com` never leaves the function).
            unsafe { CoUninitialize() };
        }
    }
}

/// Every item of the Apps folder, or `None` if the shell does not answer. Takes about half a second, as the shell puts
/// the folder together anew each time.
pub fn items() -> Option<Vec<ShellItem>> {
    let _com = Com::start();
    enumerate()
        .inspect_err(|error| eprintln!("could not read the Apps folder: {error}"))
        .ok()
}

fn enumerate() -> Result<Vec<ShellItem>> {
    let mut items = Vec::new();
    // SAFETY: plain COM calls on live interfaces; `fetched` and `next` outlive the call that fills them.
    unsafe {
        let folder: IShellItem = SHCreateItemFromParsingName(&HSTRING::from("shell:AppsFolder"), None)?;
        let found: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut next = [None];
            let mut fetched = 0;
            found.Next(&mut next, Some(&mut fetched))?;
            let [Some(item)] = next else { break };
            let (Ok(name), Ok(id)) = (
                display_name(&item, SIGDN_NORMALDISPLAY),
                display_name(&item, SIGDN_PARENTRELATIVEPARSING),
            ) else {
                continue;
            };
            let target = item
                .cast::<IShellItem2>()
                .and_then(|item| item.GetString(&LINK_TARGET))
                .map(|text| take(text))
                .ok();
            items.push(ShellItem { name, id, target });
        }
    }
    Ok(items)
}

unsafe fn display_name(item: &IShellItem, kind: SIGDN) -> Result<String> {
    // SAFETY: the shell allocates the text and leaves it to the caller.
    unsafe { item.GetDisplayName(kind).map(|text| take(text)) }
}

/// Copies a string the shell allocated, and frees it.
///
/// # Safety
/// `text` must be a string allocated by the shell, not used afterwards.
unsafe fn take(text: PWSTR) -> String {
    // SAFETY: promised by the caller.
    unsafe {
        let copied = String::from_utf16_lossy(text.as_wide());
        CoTaskMemFree(Some(text.0.cast()));
        copied
    }
}

/// The icon of the item at `path` (`shell:AppsFolder\…`) as a PNG.
pub fn icon(path: &str) -> Option<Vec<u8>> {
    let _com = Com::start();
    // SAFETY: the bitmap is deleted once, after its pixels were copied.
    let (pixels, width, height) = unsafe {
        let item: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
        let size = SIZE { cx: PIXELS, cy: PIXELS };
        // Without `SCALEUP` the shell draws a smaller icon in the middle of a frame.
        let bitmap = item.GetImage(size, SIIGBF_ICONONLY | SIIGBF_SCALEUP).ok()?;
        let copied = pixels(bitmap);
        let _ = DeleteObject(bitmap.into());
        copied?
    };
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().ok()?.write_image_data(&pixels).ok()?;
    Some(png)
}

/// The pixels of `bitmap` as RGBA from the top row down, with its width and height.
///
/// # Safety
/// `bitmap` must be a live bitmap.
unsafe fn pixels(bitmap: HBITMAP) -> Option<(Vec<u8>, u32, u32)> {
    let mut shape = BITMAP::default();
    // SAFETY: `shape` is as large as stated; `pixels` holds `height` rows of `width` 32-bit pixels, as asked for.
    let pixels = unsafe {
        if GetObjectW(bitmap.into(), size_of::<BITMAP>() as i32, Some((&raw mut shape).cast())) == 0 {
            return None;
        }
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: shape.bmWidth,
                // Negative: rows from the top down.
                biHeight: -shape.bmHeight,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0_u8; shape.bmWidth as usize * shape.bmHeight as usize * 4];
        let screen = GetDC(None);
        let rows = GetDIBits(
            screen,
            bitmap,
            0,
            shape.bmHeight as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        (rows == shape.bmHeight).then_some(pixels)?
    };
    Some((to_rgba(pixels), shape.bmWidth as u32, shape.bmHeight as u32))
}

/// Turns the shell's BGRA, whose colors are multiplied by alpha, into the plain RGBA that PNG holds.
fn to_rgba(mut pixels: Vec<u8>) -> Vec<u8> {
    // An icon without an alpha channel has 0 everywhere, which would make it invisible.
    let opaque = pixels.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0);
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = if opaque { 255 } else { u16::from(pixel[3]) };
        let plain = |color: u8| match alpha {
            0 => 0,
            _ => (u16::from(color) * 255 / alpha).min(255) as u8,
        };
        let [blue, green, red, _] = *pixel;
        *pixel = [plain(red), plain(green), plain(blue), alpha as u8];
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_separated_from_alpha_and_a_missing_alpha_means_opaque() {
        // Arrange: blue 64 at alpha 128, and a clear pixel; then red without any alpha.
        let translucent = vec![64, 0, 0, 128, 0, 0, 0, 0];
        let without_alpha = vec![0, 0, 200, 0];

        // Act / Assert
        assert_eq!(to_rgba(translucent), [0, 0, 127, 128, 0, 0, 0, 0]);
        assert_eq!(to_rgba(without_alpha), [200, 0, 0, 255]);
    }
}
