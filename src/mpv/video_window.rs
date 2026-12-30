//! Video window on Windows ("direct" mode, no copy).
//!
//! We create a child window of the GPUI window and hand it to mpv (`wid` option): mpv
//! draws into it itself with Direct3D 11, so decoded frames never leave the GPU. HDR reaches
//! the screen as HDR only if Windows' HDR mode is on and this mpv can ask for it; otherwise
//! mpv converts it to SDR (see `Mpv::set_tone_mapping`). GPUI draws its interface with DirectComposition, which
//! Windows composes *above* the child windows (`topmost`, set by our patch of GPUI's
//! renderer, see patches/README.md): where the interface is transparent, the video shows
//! through. This is the counterpart of the Wayland subsurface on Linux.
//!
//! The child window is disabled (`WS_DISABLED`): mouse events go to the GPUI window.

use std::ffi::c_void;

/// The GPUI window (`HWND`), parent of the video window.
#[derive(Clone, Copy)]
pub struct ParentWindow {
    pub hwnd: isize,
}

/// Rectangle of the video in the window, in logical pixels, + scale factor.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    /// Rounded corners: unused on Windows (the system draws the window frame).
    pub radius: f32,
    pub round_left: bool,
    pub round_right: bool,
}

#[repr(C)]
struct WndClassExW {
    size: u32,
    style: u32,
    wnd_proc: unsafe extern "system" fn(isize, u32, usize, isize) -> isize,
    cls_extra: i32,
    wnd_extra: i32,
    instance: isize,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
    icon_small: isize,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(class: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: isize,
        menu: isize,
        instance: isize,
        param: *const c_void,
    ) -> isize;
    fn DefWindowProcW(hwnd: isize, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}
#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetStockObject(object: i32) -> isize;
}

const WS_CHILD: u32 = 0x4000_0000;
const WS_DISABLED: u32 = 0x0800_0000;
const WS_CLIPCHILDREN: u32 = 0x0200_0000;
const WS_EX_NOPARENTNOTIFY: u32 = 0x0000_0004;
const BLACK_BRUSH: i32 = 4;
const SWP_NOZORDER: u32 = 0x0004;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;

/// Child window that hosts mpv's video output.
pub struct VideoWindow {
    hwnd: isize,
}

impl VideoWindow {
    /// To be called on the thread of the GPUI window (a window belongs to the thread
    /// that creates it, which must process its messages). Created hidden.
    pub fn create(parent: ParentWindow) -> Result<Self, String> {
        let class_name: Vec<u16> = "LanternVideo\0".encode_utf16().collect();
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WndClassExW {
                size: size_of::<WndClassExW>() as u32,
                style: 0,
                wnd_proc: DefWindowProcW,
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: 0,
                cursor: 0,
                background: GetStockObject(BLACK_BRUSH),
                menu_name: std::ptr::null(),
                class_name: class_name.as_ptr(),
                icon_small: 0,
            };
            // (fails if the class already exists, e.g. a second player: harmless)
            RegisterClassExW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_NOPARENTNOTIFY,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN,
                0,
                0,
                16,
                16,
                parent.hwnd,
                0,
                instance,
                std::ptr::null(),
            );
            if hwnd == 0 { Err("CreateWindowEx failed".into()) } else { Ok(Self { hwnd }) }
        }
    }

    /// Window handle, as mpv's `wid` option expects it.
    pub fn id(&self) -> i64 {
        self.hwnd as i64
    }

    /// Places the window over the video area and shows it. mpv follows its size.
    /// To be called on the thread of the GPUI window.
    pub fn place(&self, p: Placement) {
        if p.w < 1. || p.h < 1. || p.scale <= 0. {
            return;
        }
        // rounded outwards: the overflow is hidden under the (opaque) interface
        let (x, y) = ((p.x * p.scale).floor() as i32, (p.y * p.scale).floor() as i32);
        let w = (((p.x + p.w) * p.scale).ceil() as i32 - x).max(1);
        let h = (((p.y + p.h) * p.scale).ceil() as i32 - y).max(1);
        unsafe { SetWindowPos(self.hwnd, 0, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW) };
    }
}
