use winit::monitor::MonitorHandle;
use winit::window::Window;

#[cfg(windows)]
pub fn icc_profile(_: &Window, monitor: Option<&MonitorHandle>) -> Option<Vec<u8>> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Graphics::Gdi::{CreateDCW, DeleteDC, GetMonitorInfoW, MONITORINFOEXW};
    use windows_sys::Win32::UI::ColorSystem::GetICMProfileW;
    use winit::platform::windows::MonitorHandleExtWindows;

    let handle = monitor?.hmonitor() as _;
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>().try_into().ok()?;
    // SAFETY: The embedded MONITORINFO has the size of the extended structure set above.
    if unsafe { GetMonitorInfoW(handle, (&raw mut info).cast()) } == 0 {
        return None;
    }
    // SAFETY: The device name is NUL-terminated, the profile buffer holds the requested number
    // of WCHARs, and the device context is released before returning.
    let path = unsafe {
        let dc = CreateDCW(null(), info.szDevice.as_ptr(), null(), null());
        if dc.is_null() {
            return None;
        }
        let mut len = 0;
        GetICMProfileW(dc, &mut len, null_mut());
        let mut path = vec![0; len as usize];
        let found = len > 0 && GetICMProfileW(dc, &mut len, path.as_mut_ptr()) != 0;
        DeleteDC(dc);
        found.then_some(path)?
    };
    let end = path.iter().position(|&c| c == 0)?;
    // With Advanced Color, Windows exposes sRGB to legacy apps and maps it to the display.
    std::fs::read(OsString::from_wide(&path[..end])).ok()
}

#[cfg(target_os = "linux")]
pub fn icc_profile(window: &Window, monitor: Option<&MonitorHandle>) -> Option<Vec<u8>> {
    use winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use x11rb::connection::Connection;
    use x11rb::protocol::xinerama::ConnectionExt as _;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};

    let screen = match window.display_handle().ok()?.as_raw() {
        RawDisplayHandle::Xlib(handle) => handle.screen,
        RawDisplayHandle::Xcb(handle) => handle.screen,
        // Wayland leaves display conversion to the compositor, which normally assumes sRGB.
        _ => return None,
    };
    let (conn, _) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots.get(usize::try_from(screen).ok()?)?.root;
    let nr = if window.available_monitors().nth(1).is_some() {
        let pos = monitor?.position();
        let screens = conn.xinerama_query_screens().ok()?.reply().ok()?;
        screens.screen_info.iter().position(|screen| {
            (i32::from(screen.x_org), i32::from(screen.y_org)) == (pos.x, pos.y)
        })?
    } else {
        0
    };
    let name = if nr == 0 {
        "_ICC_PROFILE".to_owned()
    } else {
        format!("_ICC_PROFILE_{nr}")
    };
    let atom = conn
        .intern_atom(true, name.as_bytes())
        .ok()?
        .reply()
        .ok()?
        .atom;
    let prop = conn
        .get_property(false, root, atom, AtomEnum::ANY, 0, u32::MAX)
        .ok()?
        .reply()
        .ok()?;
    (prop.format == 8 && prop.bytes_after == 0).then_some(prop.value)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn icc_profile(_: &Window, _: Option<&MonitorHandle>) -> Option<Vec<u8>> {
    None
}
