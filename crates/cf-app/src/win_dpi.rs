//! Windows mixed-DPI drag fix for `winit 0.30.x` / `eframe 0.37`.
//!
//! ## Background
//! When dragging a window across monitors with different DPI scaling factors
//! (e.g. 100% <-> 125%) on Windows 11, `winit 0.30.13`'s `WM_DPICHANGED` handler
//! ignores the OS-provided `suggested_rect` in `lParam`, recomputes a
//! `conservative_rect` with a cursor-ratio bias, and runs a `MonitorFromRect`
//! nudge loop before calling `SetWindowPos`. That adjustment can push the
//! window back across the monitor seam, triggering another `WM_DPICHANGED` in a
//! tight feedback loop that causes the window size to oscillate or grow
//! uncontrollably (upstream `rust-windowing/winit#4041`, `#4600`, PRs `#4341`
//! and `#4694`).
//!
//! Additionally, `egui-winit` passes `min_inner_size` to `winit` as a fixed
//! `PhysicalSize` computed at the startup monitor's DPI, so `WM_GETMINMAXINFO`
//! clamps the window with stale physical bounds after crossing monitors.
//!
//! ## Approach
//! Install a lightweight Win32 window subclass (`SetWindowSubclass`) on the
//! root `HWND`:
//! 1. Forward `WM_DPICHANGED` to `winit` so `winit` still updates its internal
//!    `scale_factor` and emits `WindowEvent::ScaleFactorChanged` to `egui`.
//! 2. While `winit`'s synchronous `WM_DPICHANGED` handler is running, intercept
//!    its `SetWindowPos` via `WM_WINDOWPOSCHANGING` and replace the buggy
//!    position/size with the OS-suggested `RECT` from `WM_DPICHANGED` (matching
//!    Microsoft's PerMonitorV2 guidance and upstream `winit` PRs `#4341`/`#4694`).
//! 3. In `WM_GETMINMAXINFO`, compute `ptMinTrackSize` from the logical minimum
//!    inner size at the active DPI so dragging to a lower-DPI monitor is never
//!    clamped by the higher-DPI monitor's physical minimum.

/// Logical minimum inner window size shared by `ViewportBuilder` and the
/// Windows DPI subclass.
pub const MIN_WINDOW_SIZE: [f32; 2] = [960.0, 620.0];

/// Installs the mixed-DPI subclass on the root window (no-op off Windows).
#[cfg(not(target_os = "windows"))]
pub fn install(_cc: &eframe::CreationContext<'_>, _min_inner_logical: [f32; 2]) {}

/// Installs the mixed-DPI subclass on the root `HWND`.
#[cfg(target_os = "windows")]
pub fn install(cc: &eframe::CreationContext<'_>, min_inner_logical: [f32; 2]) {
    win32::install(cc, min_inner_logical);
}

/// Pure decision helpers shared by the Win32 subclass and unit tests.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod logic {
    /// Standard 100% Windows DPI baseline.
    pub const BASE_DPI: u32 = 96;
    /// First Windows 11 build number.
    pub const WIN11_MIN_BUILD: u32 = 22000;

    /// Returns true if the OS version tuple represents Windows 11 or newer.
    pub fn is_win11_version(major: u32, build: u32) -> bool {
        major > 10 || (major == 10 && build >= WIN11_MIN_BUILD)
    }

    /// Upstream `winit#4341` uses the OS-suggested rect unconditionally on
    /// Windows 11+, and `winit#4694` uses it during live move/size drags on
    /// older Windows 10 builds as well.
    pub fn should_use_suggested_rect(is_win11: bool, in_size_move: bool) -> bool {
        is_win11 || in_size_move
    }

    /// Returns true when a rectangle has strictly positive width and height.
    pub fn has_positive_area(left: i32, top: i32, right: i32, bottom: i32) -> bool {
        right > left && bottom > top
    }

    /// Only override `SetWindowPos` calls that actually move and resize the
    /// window (like winit's `WM_DPICHANGED` `SetWindowPos`), never flag-only
    /// updates that carry `SWP_NOMOVE` or `SWP_NOSIZE`.
    pub fn should_override_windowpos(flags: u32, swp_nomove: u32, swp_nosize: u32) -> bool {
        (flags & (swp_nomove | swp_nosize)) == 0
    }

    /// Scales a logical minimum client size to physical pixels for `dpi`.
    pub fn scale_logical_min_size(min_logical: [f32; 2], dpi: u32) -> (i32, i32) {
        let effective_dpi = if dpi == 0 { BASE_DPI } else { dpi };
        let scale = f64::from(effective_dpi) / f64::from(BASE_DPI);
        let width = (f64::from(min_logical[0]) * scale).round().max(1.0) as i32;
        let height = (f64::from(min_logical[1]) * scale).round().max(1.0) as i32;
        (width, height)
    }
}

#[cfg(target_os = "windows")]
mod win32 {
    use super::logic;
    use raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    use std::ffi::c_void;
    use std::mem;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, NTSTATUS, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{InvalidateRect, ScreenToClient};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleA, GetProcAddress};
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, IsZoomed, MINMAXINFO, SIZE_MINIMIZED, SWP_NOMOVE, SWP_NOSIZE, WINDOWPOS,
        WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_NCDESTROY,
        WM_NCHITTEST, WM_SIZE, WM_WINDOWPOSCHANGING,
    };

    fn resize_hit(x: i32, y: i32, width: i32, height: i32, edge: i32) -> u32 {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
            HTTOPRIGHT,
        };
        match (x < edge, x >= width - edge, y < edge, y >= height - edge) {
            (true, _, true, _) => HTTOPLEFT,
            (_, true, true, _) => HTTOPRIGHT,
            (true, _, _, true) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (true, _, _, _) => HTLEFT,
            (_, true, _, _) => HTRIGHT,
            (_, _, true, _) => HTTOP,
            (_, _, _, true) => HTBOTTOM,
            _ => HTCLIENT,
        }
    }

    /// Unique identifier for our ComCtl32 window subclass (`"CFDP"`).
    const SUBCLASS_ID: usize = 0x4346_4450;

    #[derive(Clone, Copy)]
    struct PendingDpiChange {
        dpi: u32,
        suggested_rect: Option<RECT>,
    }

    struct DpiSubclassState {
        is_win11: bool,
        in_size_move: bool,
        min_inner_logical: [f32; 2],
        active_dpi_change: Option<PendingDpiChange>,
    }

    pub fn install(cc: &eframe::CreationContext<'_>, min_inner_logical: [f32; 2]) {
        let Ok(handle) = cc.window_handle() else {
            log::warn!("win_dpi: CreationContext did not provide a window handle");
            return;
        };
        let RawWindowHandle::Win32(win32_handle) = handle.as_raw() else {
            return;
        };
        let hwnd = win32_handle.hwnd.get() as *mut c_void as HWND;
        if hwnd.is_null() {
            return;
        }

        let is_win11 = is_windows_11_or_newer();
        let state = Box::new(DpiSubclassState {
            is_win11,
            in_size_move: false,
            min_inner_logical,
            active_dpi_change: None,
        });
        let state_ptr = Box::into_raw(state);

        // SAFETY: `hwnd` is a valid top-level window handle on the UI thread;
        // `state_ptr` is freed either immediately below on failure or in
        // `WM_NCDESTROY` when the window is destroyed.
        let installed = unsafe {
            SetWindowSubclass(
                hwnd,
                Some(dpi_subclass_proc),
                SUBCLASS_ID,
                state_ptr as usize,
            )
        };
        if installed == 0 {
            log::warn!("win_dpi: SetWindowSubclass failed; DPI drag fix not active");
            // SAFETY: Subclass was not installed, so we still own `state_ptr`.
            unsafe {
                drop(Box::from_raw(state_ptr));
            }
        } else {
            log::debug!("win_dpi: installed mixed-DPI subclass (win11={is_win11})");
        }
    }

    fn is_windows_11_or_newer() -> bool {
        static IS_WIN11: OnceLock<bool> = OnceLock::new();
        *IS_WIN11.get_or_init(|| {
            type RtlGetVersionFn = unsafe extern "system" fn(*mut OSVERSIONINFOW) -> NTSTATUS;

            // SAFETY: `ntdll.dll` is always loaded in every Win32 process and
            // `RtlGetVersion` reports the true OS build even without a
            // compatibility manifest.
            unsafe {
                let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
                if ntdll.is_null() {
                    return false;
                }
                let Some(proc_addr) = GetProcAddress(ntdll, c"RtlGetVersion".as_ptr().cast())
                else {
                    return false;
                };
                let rtl_get_version: RtlGetVersionFn = mem::transmute(proc_addr);
                let mut info: OSVERSIONINFOW = mem::zeroed();
                info.dwOSVersionInfoSize = mem::size_of::<OSVERSIONINFOW>() as u32;
                let status = rtl_get_version(&mut info);
                status >= 0 && logic::is_win11_version(info.dwMajorVersion, info.dwBuildNumber)
            }
        })
    }

    /// Win32 subclass window procedure installed on ClipForge's main window.
    ///
    /// SAFETY: Called only by Windows on the UI thread with `dw_ref_data` set
    /// to the `Box<DpiSubclassState>` allocated in `install`. The pointer stays
    /// valid until `WM_NCDESTROY` removes the subclass and drops the box.
    unsafe extern "system" fn dpi_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        uid_subclass: usize,
        dw_ref_data: usize,
    ) -> LRESULT {
        if dw_ref_data == 0 {
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
        let state_ptr = dw_ref_data as *mut DpiSubclassState;

        match msg {
            WM_NCHITTEST => {
                use windows_sys::Win32::UI::WindowsAndMessaging::{HTCAPTION, HTCLIENT};
                let mut rect = RECT::default();
                // The maximized outer frame extends beyond the work area.
                // Hit-test in the same client coordinates as the painted controls.
                let mut point = POINT {
                    x: lparam as i16 as i32,
                    y: (lparam >> 16) as i16 as i32,
                };
                if GetClientRect(hwnd, &mut rect) == 0 || ScreenToClient(hwnd, &mut point) == 0 {
                    return DefSubclassProc(hwnd, msg, wparam, lparam);
                }
                let POINT { x, y } = point;
                let width = rect.right - rect.left;
                if IsZoomed(hwnd) == 0 {
                    let edge = (5 * GetDpiForWindow(hwnd) as i32 + 48) / 96;
                    let hit = resize_hit(x, y, width, rect.bottom - rect.top, edge);
                    if hit != HTCLIENT {
                        return hit as LRESULT;
                    }
                }
                if crate::title_bar::is_caption(x, y, width) {
                    HTCAPTION as LRESULT
                } else {
                    HTCLIENT as LRESULT
                }
            }
            WM_ENTERSIZEMOVE => {
                (*state_ptr).in_size_move = true;
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_SIZE if wparam != SIZE_MINIMIZED as usize && lparam != 0 => {
                // Let winit resize the swap chain before invalidating the entire
                // client area, including pixels newly exposed by live resize.
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                InvalidateRect(hwnd, std::ptr::null(), 0);
                res
            }
            WM_EXITSIZEMOVE => {
                (*state_ptr).in_size_move = false;
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                // A paint during the modal sizing loop can use the preceding size.
                InvalidateRect(hwnd, std::ptr::null(), 0);
                res
            }
            WM_DPICHANGED => {
                let new_dpi = (wparam as u32) & 0xffff;
                let suggested = if lparam != 0 {
                    let rect = *(lparam as *const RECT);
                    logic::has_positive_area(rect.left, rect.top, rect.right, rect.bottom)
                        .then_some(rect)
                } else {
                    None
                };

                let use_suggested = logic::should_use_suggested_rect(
                    (*state_ptr).is_win11,
                    (*state_ptr).in_size_move,
                );
                let prev = (*state_ptr).active_dpi_change;
                (*state_ptr).active_dpi_change = Some(PendingDpiChange {
                    dpi: new_dpi,
                    suggested_rect: if use_suggested { suggested } else { None },
                });

                log::debug!(
                    "win_dpi: WM_DPICHANGED dpi={new_dpi} in_size_move={} use_suggested={use_suggested}",
                    (*state_ptr).in_size_move
                );

                // Forward to winit so it updates `scale_factor` and notifies egui.
                // winit's synchronous `SetWindowPos` re-enters `WM_WINDOWPOSCHANGING`
                // and `WM_GETMINMAXINFO` below before this call returns.
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                (*state_ptr).active_dpi_change = prev;
                InvalidateRect(hwnd, std::ptr::null(), 0);
                res
            }
            WM_WINDOWPOSCHANGING => {
                if lparam != 0 {
                    let wp = &mut *(lparam as *mut WINDOWPOS);
                    if logic::should_override_windowpos(wp.flags, SWP_NOMOVE, SWP_NOSIZE) {
                        if let Some(pending) = (*state_ptr).active_dpi_change.as_mut() {
                            if let Some(rect) = pending.suggested_rect.take() {
                                let new_w = rect.right - rect.left;
                                let new_h = rect.bottom - rect.top;
                                log::debug!(
                                    "win_dpi: applying OS suggested rect ({}, {}, {}x{}) instead of winit ({}, {}, {}x{})",
                                    rect.left,
                                    rect.top,
                                    new_w,
                                    new_h,
                                    wp.x,
                                    wp.y,
                                    wp.cx,
                                    wp.cy
                                );
                                wp.x = rect.left;
                                wp.y = rect.top;
                                wp.cx = new_w;
                                wp.cy = new_h;
                            }
                        }
                    }
                }
                // Still forward to winit so its fullscreen enforcement stays intact.
                DefSubclassProc(hwnd, msg, wparam, lparam)
            }
            WM_GETMINMAXINFO => {
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                if lparam != 0 {
                    let dpi = (*state_ptr)
                        .active_dpi_change
                        .map(|p| p.dpi)
                        .filter(|&d| d > 0)
                        .unwrap_or_else(|| GetDpiForWindow(hwnd));
                    let (min_w, min_h) =
                        logic::scale_logical_min_size((*state_ptr).min_inner_logical, dpi);
                    // With decorations disabled the entire window is client area.
                    let mmi = &mut *(lparam as *mut MINMAXINFO);
                    mmi.ptMinTrackSize.x = min_w;
                    mmi.ptMinTrackSize.y = min_h;
                }
                res
            }
            WM_NCDESTROY => {
                let res = DefSubclassProc(hwnd, msg, wparam, lparam);
                RemoveWindowSubclass(hwnd, Some(dpi_subclass_proc), uid_subclass);
                drop(Box::from_raw(state_ptr));
                res
            }
            _ => DefSubclassProc(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::logic;
    use super::MIN_WINDOW_SIZE;

    #[test]
    fn detects_win11_builds_accurately() {
        assert!(!logic::is_win11_version(10, 19045));
        assert!(!logic::is_win11_version(10, 21999));
        assert!(logic::is_win11_version(10, 22000));
        assert!(logic::is_win11_version(10, 26100));
        assert!(logic::is_win11_version(11, 0));
    }

    #[test]
    fn uses_suggested_rect_on_win11_or_during_drag() {
        assert!(logic::should_use_suggested_rect(true, false));
        assert!(logic::should_use_suggested_rect(true, true));
        assert!(logic::should_use_suggested_rect(false, true));
        assert!(!logic::should_use_suggested_rect(false, false));
    }

    #[test]
    fn rejects_empty_or_inverted_rects() {
        assert!(logic::has_positive_area(-1920, 0, -640, 840));
        assert!(!logic::has_positive_area(100, 100, 100, 500));
        assert!(!logic::has_positive_area(200, 100, 100, 500));
        assert!(!logic::has_positive_area(0, 500, 500, 500));
    }

    #[test]
    fn overrides_only_move_and_size_windowpos() {
        const NOMOVE: u32 = 0x0002;
        const NOSIZE: u32 = 0x0001;
        const NOZORDER: u32 = 0x0004;
        const NOACTIVATE: u32 = 0x0010;

        assert!(logic::should_override_windowpos(
            NOZORDER | NOACTIVATE,
            NOMOVE,
            NOSIZE
        ));
        assert!(!logic::should_override_windowpos(
            NOMOVE | NOZORDER,
            NOMOVE,
            NOSIZE
        ));
        assert!(!logic::should_override_windowpos(
            NOSIZE | NOZORDER,
            NOMOVE,
            NOSIZE
        ));
        assert!(!logic::should_override_windowpos(
            NOMOVE | NOSIZE,
            NOMOVE,
            NOSIZE
        ));
    }

    #[test]
    fn scales_logical_min_size_for_100_and_125_percent() {
        assert_eq!(
            logic::scale_logical_min_size(MIN_WINDOW_SIZE, 96),
            (960, 620)
        );
        assert_eq!(
            logic::scale_logical_min_size(MIN_WINDOW_SIZE, 120),
            (1200, 775)
        );
        assert_eq!(
            logic::scale_logical_min_size(MIN_WINDOW_SIZE, 144),
            (1440, 930)
        );
        assert_eq!(
            logic::scale_logical_min_size(MIN_WINDOW_SIZE, 0),
            (960, 620)
        );
    }
}
