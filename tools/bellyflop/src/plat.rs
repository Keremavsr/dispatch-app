//! The few types the platform layers share: a window, a point and a rectangle in screen coordinates
//! (pixels on Windows, points on the mac, both from the top left of the main screen).
#[cfg(windows)] pub use windows::Win32::Foundation::{HWND, POINT, RECT};

#[cfg(target_os = "macos")]
mod mac {
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq)] pub struct POINT { pub x: i32, pub y: i32 }
    #[derive(Clone, Copy, Default, Debug, PartialEq, Eq)] pub struct RECT { pub left: i32, pub top: i32, pub right: i32, pub bottom: i32 }
    /// A window by its number on the screen (CGWindowID); null is none.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)] pub struct HWND(pub *mut core::ffi::c_void);
    impl Default for HWND { fn default() -> Self { HWND(std::ptr::null_mut()) } }
    unsafe impl Send for HWND {} unsafe impl Sync for HWND {}
    impl HWND { pub fn id(self) -> u32 { self.0 as usize as u32 } pub fn of(id: u32) -> Self { HWND(id as usize as *mut _) } }
}
#[cfg(target_os = "macos")] pub use mac::*;
