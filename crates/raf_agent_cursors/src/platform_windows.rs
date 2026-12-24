//! Windows layered window backend using raw Win32 FFI.
//!
//! No third-party windowing dependency is used: the overlay is a transparent,
//! click-through, no-activate, topmost popup that tracks the editor client
//! area by process id and presents premultiplied BGRA frames with
//! `UpdateLayeredWindow`.

use crate::render::Frame;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::{null, null_mut};
use std::sync::Once;

type Hwnd = *mut c_void;
type Hdc = *mut c_void;
type HBitmap = *mut c_void;
type HGDIOBJ = *mut c_void;
type Hinstance = *mut c_void;
type Wparam = usize;
type Lparam = isize;
type Lresult = isize;
type Bool = i32;

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_LAYERED: u32 = 0x0008_0000;
const WS_EX_TRANSPARENT: u32 = 0x0000_0020;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const WS_EX_TOPMOST: u32 = 0x0000_0008;
const SWP_NOACTIVATE: u32 = 0x0010;
const SWP_SHOWWINDOW: u32 = 0x0040;
const SW_HIDE: i32 = 0;
const PM_REMOVE: u32 = 1;
const ULW_ALPHA: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OverlayRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct Size {
    cx: i32,
    cy: i32,
}

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct BlendFunction {
    blend_op: u8,
    blend_flags: u8,
    source_constant_alpha: u8,
    alpha_format: u8,
}

#[repr(C)]
struct BitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[repr(C)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 1],
}

#[repr(C)]
struct WndClassExW {
    cb_size: u32,
    style: u32,
    wnd_proc: unsafe extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: Hinstance,
    h_icon: *mut c_void,
    h_cursor: *mut c_void,
    hbr_background: *mut c_void,
    menu_name: *const u16,
    class_name: *const u16,
    h_icon_sm: *mut c_void,
}

#[repr(C)]
struct Msg {
    hwnd: Hwnd,
    message: u32,
    wparam: Wparam,
    lparam: Lparam,
    time: u32,
    pt: Point,
    l_private: u32,
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassExW(wc: *const WndClassExW) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: *mut c_void,
        instance: Hinstance,
        param: *mut c_void,
    ) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> Bool;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: Wparam, lparam: Lparam) -> Lresult;
    fn ShowWindow(hwnd: Hwnd, cmd_show: i32) -> Bool;
    fn UpdateLayeredWindow(
        hwnd: Hwnd,
        hdc_dst: Hdc,
        ppt_dst: *mut Point,
        psize: *mut Size,
        hdc_src: Hdc,
        ppt_src: *mut Point,
        cr_key: u32,
        pblend: *mut BlendFunction,
        flags: u32,
    ) -> Bool;
    fn GetDC(hwnd: Hwnd) -> Hdc;
    fn ReleaseDC(hwnd: Hwnd, hdc: Hdc) -> i32;
    fn SetWindowPos(
        hwnd: Hwnd,
        insert_after: Hwnd,
        x: i32,
        y: i32,
        cx: i32,
        cy: i32,
        flags: u32,
    ) -> Bool;
    fn EnumWindows(
        callback: unsafe extern "system" fn(Hwnd, Lparam) -> Bool,
        lparam: Lparam,
    ) -> Bool;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn IsWindowVisible(hwnd: Hwnd) -> Bool;
    fn IsIconic(hwnd: Hwnd) -> Bool;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn GetClientRect(hwnd: Hwnd, rect: *mut Rect) -> Bool;
    fn ClientToScreen(hwnd: Hwnd, point: *mut Point) -> Bool;
    fn GetForegroundWindow() -> Hwnd;
    fn PeekMessageW(
        msg: *mut Msg,
        hwnd: Hwnd,
        filter_min: u32,
        filter_max: u32,
        remove: u32,
    ) -> Bool;
    fn TranslateMessage(msg: *const Msg) -> Bool;
    fn DispatchMessageW(msg: *const Msg) -> Lresult;
    fn SetProcessDPIAware() -> Bool;
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateCompatibleDC(hdc: Hdc) -> Hdc;
    fn DeleteDC(hdc: Hdc) -> Bool;
    fn CreateDIBSection(
        hdc: Hdc,
        bmi: *const BitmapInfo,
        usage: u32,
        bits: *mut *mut c_void,
        section: *mut c_void,
        offset: u32,
    ) -> HBitmap;
    fn SelectObject(hdc: Hdc, object: HGDIOBJ) -> HGDIOBJ;
    fn DeleteObject(object: HGDIOBJ) -> Bool;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Hinstance;
    fn GetProcAddress(module: Hinstance, name: *const u8) -> *mut c_void;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
    fn GetExitCodeProcess(handle: *mut c_void, exit_code: *mut u32) -> Bool;
    fn CloseHandle(handle: *mut c_void) -> Bool;
    fn GetLastError() -> u32;
}

static DPI_ONCE: Once = Once::new();

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: Hwnd,
    msg: u32,
    wparam: Wparam,
    lparam: Lparam,
) -> Lresult {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn enable_dpi_awareness() {
    let module_name = wide("user32.dll");
    let module = GetModuleHandleW(module_name.as_ptr());
    if !module.is_null() {
        let address = GetProcAddress(module, b"SetProcessDpiAwarenessContext\0".as_ptr());
        if !address.is_null() {
            let set_context: unsafe extern "system" fn(*mut c_void) -> Bool =
                std::mem::transmute(address);
            // DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2 (-4)
            let _ = set_context((-4isize) as *mut c_void);
            return;
        }
    }
    let _ = SetProcessDPIAware();
}

struct DibSurface {
    width: usize,
    height: usize,
    mem_dc: Hdc,
    bitmap: HBitmap,
    old_bitmap: HGDIOBJ,
    bits: *mut u8,
}

impl DibSurface {
    unsafe fn create(width: usize, height: usize) -> Result<Self, String> {
        let mem_dc = CreateCompatibleDC(null_mut());
        if mem_dc.is_null() {
            return Err(format!(
                "CreateCompatibleDC failed (error {})",
                GetLastError()
            ));
        }
        let bmi = BitmapInfo {
            header: BitmapInfoHeader {
                bi_size: size_of::<BitmapInfoHeader>() as u32,
                bi_width: width as i32,
                bi_height: -(height as i32),
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0, // BI_RGB
                bi_size_image: (width * height * 4) as u32,
                bi_x_pels_per_meter: 0,
                bi_y_pels_per_meter: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            colors: [0],
        };
        let mut bits: *mut c_void = null_mut();
        let bitmap = CreateDIBSection(mem_dc, &bmi, 0, &mut bits, null_mut(), 0);
        if bitmap.is_null() || bits.is_null() {
            let error = GetLastError();
            let _ = DeleteDC(mem_dc);
            return Err(format!("CreateDIBSection failed (error {error})"));
        }
        let old_bitmap = SelectObject(mem_dc, bitmap);
        Ok(Self {
            width,
            height,
            mem_dc,
            bitmap,
            old_bitmap,
            bits: bits as *mut u8,
        })
    }
}

impl Drop for DibSurface {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_null() {
                if !self.old_bitmap.is_null() {
                    SelectObject(self.mem_dc, self.old_bitmap);
                }
                if !self.bitmap.is_null() {
                    let _ = DeleteObject(self.bitmap);
                }
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }
}

pub struct OverlayWindow {
    hwnd: Hwnd,
    dib: Option<DibSurface>,
    pixels: Vec<u8>,
    shown: bool,
    last_rect: Option<OverlayRect>,
}

impl OverlayWindow {
    pub fn new() -> Result<Self, String> {
        DPI_ONCE.call_once(|| unsafe {
            enable_dpi_awareness();
        });
        unsafe {
            let hinstance = GetModuleHandleW(null());
            let class_name = wide("RafAgentCursorsOverlay");
            let wc = WndClassExW {
                cb_size: size_of::<WndClassExW>() as u32,
                style: 0,
                wnd_proc: overlay_wnd_proc,
                cb_cls_extra: 0,
                cb_wnd_extra: 0,
                h_instance: hinstance,
                h_icon: null_mut(),
                h_cursor: null_mut(),
                hbr_background: null_mut(),
                menu_name: null(),
                class_name: class_name.as_ptr(),
                h_icon_sm: null_mut(),
            };
            let atom = RegisterClassExW(&wc);
            if atom == 0 {
                let error = GetLastError();
                if error != 1410 {
                    return Err(format!("RegisterClassExW failed (error {error})"));
                }
            }
            let title = wide("");
            let ex_style = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_TOPMOST;
            let hwnd = CreateWindowExW(
                ex_style,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                hinstance,
                null_mut(),
            );
            if hwnd.is_null() {
                return Err(format!("CreateWindowExW failed (error {})", GetLastError()));
            }
            Ok(Self {
                hwnd,
                dib: None,
                pixels: Vec::new(),
                shown: false,
                last_rect: None,
            })
        }
    }

    pub fn present<F: FnOnce(&mut Frame)>(
        &mut self,
        rect: OverlayRect,
        draw: F,
    ) -> Result<(), String> {
        let width = rect.width.clamp(1, 16384) as usize;
        let height = rect.height.clamp(1, 16384) as usize;
        let needs_dib = self.dib.as_ref().map_or(true, |surface| {
            surface.width != width || surface.height != height
        });
        if needs_dib {
            let surface = unsafe { DibSurface::create(width, height)? };
            self.dib = Some(surface);
            self.pixels.resize(width * height * 4, 0);
        }
        self.pixels.fill(0);
        {
            let mut frame = Frame::new(width, height, &mut self.pixels);
            draw(&mut frame);
        }
        let (mem_dc, dib_bits) = match self.dib.as_ref() {
            Some(surface) => (surface.mem_dc, surface.bits),
            None => return Err("overlay DIB surface missing".to_string()),
        };
        let byte_count = width * height * 4;
        if byte_count == self.pixels.len() && !dib_bits.is_null() {
            unsafe {
                std::ptr::copy_nonoverlapping(self.pixels.as_ptr(), dib_bits, byte_count);
            }
        }
        unsafe {
            if !self.shown || self.last_rect != Some(rect) {
                let topmost = (-1isize) as Hwnd; // HWND_TOPMOST
                let ok = SetWindowPos(
                    self.hwnd,
                    topmost,
                    rect.x,
                    rect.y,
                    rect.width.max(1),
                    rect.height.max(1),
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                if ok == 0 {
                    return Err(format!("SetWindowPos failed (error {})", GetLastError()));
                }
                self.last_rect = Some(rect);
                self.shown = true;
            }
            let screen_dc = GetDC(null_mut());
            if screen_dc.is_null() {
                return Err(format!("GetDC failed (error {})", GetLastError()));
            }
            let mut source_point = Point { x: 0, y: 0 };
            let mut blend = BlendFunction {
                blend_op: 0, // AC_SRC_OVER
                blend_flags: 0,
                source_constant_alpha: 255,
                alpha_format: 1, // AC_SRC_ALPHA
            };
            let ok = UpdateLayeredWindow(
                self.hwnd,
                screen_dc,
                null_mut(),
                null_mut(),
                mem_dc,
                &mut source_point,
                0,
                &mut blend,
                ULW_ALPHA,
            );
            let error = if ok == 0 { Some(GetLastError()) } else { None };
            let _ = ReleaseDC(null_mut(), screen_dc);
            if let Some(error) = error {
                return Err(format!("UpdateLayeredWindow failed (error {error})"));
            }
        }
        Ok(())
    }

    pub fn hide(&mut self) {
        if self.shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
            self.last_rect = None;
        }
    }

    pub fn pump(&mut self) {
        unsafe {
            let mut message: Msg = std::mem::zeroed();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                let _ = TranslateMessage(&message);
                let _ = DispatchMessageW(&message);
            }
        }
    }
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_null() {
                if self.shown {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
                let _ = DestroyWindow(self.hwnd);
                self.hwnd = null_mut();
            }
        }
    }
}

struct EnumSearch {
    pid: u32,
    best: Hwnd,
    best_area: i64,
}

unsafe extern "system" fn enum_windows_callback(hwnd: Hwnd, lparam: Lparam) -> Bool {
    let search = &mut *(lparam as *mut EnumSearch);
    let mut window_pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut window_pid);
    if window_pid != search.pid {
        return 1;
    }
    if IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
        return 1;
    }
    if GetWindowTextLengthW(hwnd) <= 0 {
        return 1;
    }
    let mut rect = Rect {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if GetClientRect(hwnd, &mut rect) == 0 {
        return 1;
    }
    let width = (rect.right - rect.left) as i64;
    let height = (rect.bottom - rect.top) as i64;
    if width <= 0 || height <= 0 {
        return 1;
    }
    let area = width * height;
    if area > search.best_area {
        search.best = hwnd;
        search.best_area = area;
    }
    1
}

/// Finds the main visible editor window for `pid` and returns its client area
/// in screen coordinates. Returns `None` when the editor is not the foreground
/// application, is minimized, or has no eligible top-level window yet.
pub fn find_editor_rect(pid: u32) -> Option<OverlayRect> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let foreground = GetForegroundWindow();
        if foreground.is_null() {
            return None;
        }
        let mut foreground_pid = 0u32;
        GetWindowThreadProcessId(foreground, &mut foreground_pid);
        if foreground_pid != pid {
            return None;
        }
        let mut search = EnumSearch {
            pid,
            best: null_mut(),
            best_area: 0,
        };
        let _ = EnumWindows(
            enum_windows_callback,
            (&mut search as *mut EnumSearch) as Lparam,
        );
        if search.best.is_null() {
            return None;
        }
        let mut rect = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetClientRect(search.best, &mut rect) == 0 {
            return None;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        if width <= 0 || height <= 0 {
            return None;
        }
        let mut origin = Point { x: 0, y: 0 };
        if ClientToScreen(search.best, &mut origin) == 0 {
            return None;
        }
        Some(OverlayRect {
            x: origin.x,
            y: origin.y,
            width,
            height,
        })
    }
}

pub fn startup_notice() -> Option<&'static str> {
    None
}

pub fn process_is_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: u32 = 5;
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(handle, &mut code);
        let _ = CloseHandle(handle);
        ok != 0 && code == STILL_ACTIVE
    }
}
