//! Win32 plumbing: DPI awareness, the layered window, its DIB surface, and the
//! diagnostic probes used by the verification runs (`--hit`, `--pixels`).

use std::ffi::c_void;

use windows::core::{Result, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EnumDisplayDevicesW,
    EnumDisplayMonitors, GetDC, GetMonitorInfoW, GetPixel, MonitorFromWindow, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS, DISPLAY_DEVICEW,
    HBITMAP, HBRUSH, HDC, HGDIOBJ, HMONITOR, MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, GetDpiForSystem, GetDpiForWindow, SetProcessDpiAwarenessContext,
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const CLASS_NAME: &str = "NetGlassNative";

pub fn dpi_aware() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

pub fn dpi_scale() -> f32 {
    unsafe { GetDpiForSystem() as f32 / 96.0 }
}

/// 窗口所在显示器的 DPI 缩放（PMv2 下跨屏会变；`WM_DPICHANGED` 之后用它复核）。
pub fn dpi_scale_for(hwnd: HWND) -> f32 {
    unsafe { GetDpiForWindow(hwnd) as f32 / 96.0 }
}

// 屏幕 DC 缓存：ULW 每帧都要一个屏幕 DC，反复 GetDC/ReleaseDC 在 15 fps
// 呼吸路径上是可见开销。进程退出时由系统回收，不需要手动释放。
//
// **跨 DPI 屏移动时必须作废**（T3 复核留的联动验证项）：缓存的 DC 绑定在
// 取它时的那块显示器上，`WM_DPICHANGED` 之后继续用旧 DC 会让 ULW 落位偏移。
// 缓存与作废必须共用同一个 thread_local（T7 review 发现：曾各自内联一份，
// 导致 reset 清的是自己的空缓存，旧 DC 永不失效）。
thread_local! {
    static SCREEN_DC: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

fn screen_dc() -> HDC {
    SCREEN_DC.with(|c| {
        let v = c.get();
        if v != 0 {
            return HDC(v as *mut c_void);
        }
        let dc = unsafe { GetDC(None) };
        c.set(dc.0 as isize);
        dc
    })
}

/// 丢掉缓存的屏幕 DC（`WM_DPICHANGED` 用）。下一次 `present_dc` 会重新取。
pub fn reset_screen_dc() {
    SCREEN_DC.with(|c| {
        let v = c.get();
        if v != 0 {
            unsafe {
                ReleaseDC(None, HDC(v as *mut c_void));
            }
            c.set(0);
        }
    })
}

/// A 32bpp premultiplied-ARGB DIB with its memory DC -- the surface that both
/// Direct2D (as a DC render target) and UpdateLayeredWindow consume.
pub struct Surface {
    pub hwnd: Option<HWND>,
    pub mem_dc: HDC,
    pub dib: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
    pub w: i32,
    pub h: i32,
}

unsafe impl Send for Surface {}

impl Surface {
    pub fn new(hwnd: Option<HWND>, w: i32, h: i32) -> Result<Self> {
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    // negative => top-down rows, matching D2D's expectations
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: 0, // BI_RGB
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let mem_dc = CreateCompatibleDC(None);
            let old = SelectObject(mem_dc, HGDIOBJ(dib.0));
            // Start fully transparent: nothing outside the ellipse may ever be opaque.
            std::ptr::write_bytes(bits as *mut u8, 0, (w * h * 4) as usize);
            Ok(Self {
                hwnd,
                mem_dc,
                dib,
                old,
                bits: bits as *mut u8,
                w,
                h,
            })
        }
    }

    #[allow(dead_code)]
    pub fn present(&self, x: i32, y: i32) -> Result<()> {
        self.present_rect(x, y, self.w, self.h)
    }

    /// ULW 的 pptDst + psize 可以逐帧改位置与尺寸，形变因此不需要 SetWindowPos，
    /// 也不会和窗口 resize 抢主线程（spec §2 D8）。
    ///
    /// 源图取 `pptSrc=(0,0)` 起的 psize 区域：DIB 比 psize 大时是 1:1 裁切、
    /// **不缩放**，所以形变帧必须按当前矩形重画（T5 的 `render::ShapePainter`），
    /// 不能拿整张卡片的位图去缩——那会把文字拉花。
    pub fn present_rect(&self, x: i32, y: i32, w: i32, h: i32) -> Result<()> {
        self.present_rect_alpha(x, y, w, h, 255)
    }

    /// 带全局不透明度的呈现：`.card.out` 的 220 ms 淡出/淡入用
    /// `BLENDFUNCTION::SourceConstantAlpha` 实现，不必重画内容。
    pub fn present_rect_alpha(&self, x: i32, y: i32, w: i32, h: i32, alpha: u8) -> Result<()> {
        match self.hwnd {
            Some(hwnd) => present_dc(hwnd, self.mem_dc, x, y, w, h, alpha),
            None => Ok(()),
        }
    }

    /// Reads the alpha byte straight out of the DIB (BGRA, top-down).
    pub fn alpha_at(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return 0;
        }
        unsafe { *self.bits.add(((y * self.w + x) * 4 + 3) as usize) }
    }

    pub fn bgra_at(&self, x: i32, y: i32) -> (u8, u8, u8, u8) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return (0, 0, 0, 0);
        }
        unsafe {
            let p = self.bits.add(((y * self.w + x) * 4) as usize);
            (*p, *p.add(1), *p.add(2), *p.add(3))
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.mem_dc, self.old);
            let _ = DeleteObject(HGDIOBJ(self.dib.0));
            let _ = DeleteDC(self.mem_dc);
        }
    }
}

/// 把任意 32bpp premultiplied DIB 的 DC 贴到 layered window 上（形变帧共用）。
pub fn present_dc(
    hwnd: HWND,
    src_dc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    alpha: u8,
) -> Result<()> {
    unsafe {
        let dst = POINT { x, y };
        let size = SIZE {
            cx: w.max(1),
            cy: h.max(1),
        };
        let src = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: 0, // AC_SRC_OVER
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: 1, // AC_SRC_ALPHA
        };
        // 每帧 GetDC/ReleaseDC 是可见开销（15 fps 呼吸）；缓存屏幕 DC。
        let screen = screen_dc();
        UpdateLayeredWindow(
            hwnd,
            Some(screen),
            Some(&dst),
            Some(&size),
            Some(src_dc),
            Some(&src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        )
    }
}

pub struct WindowConfig {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// false 时创建即隐藏（`--silent` 自启动不显窗）。
    pub visible: bool,
}

pub fn create_window(cfg: &WindowConfig, proc: WNDPROC) -> Result<HWND> {
    unsafe {
        let hinstance = GetModuleHandleW(None)?;
        let cls = wide(CLASS_NAME);
        let wc = WNDCLASSW {
            style: WNDCLASS_STYLES(0),
            lpfnWndProc: proc,
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: windows::Win32::Foundation::HINSTANCE(hinstance.0),
            hIcon: HICON::default(),
            hCursor: HCURSOR::default(),
            hbrBackground: HBRUSH::default(),
            lpszMenuName: PCWSTR::null(),
            lpszClassName: PCWSTR(cls.as_ptr()),
        };
        let _ = RegisterClassW(&wc);
        let style = if cfg.visible {
            WS_POPUP | WS_VISIBLE
        } else {
            WS_POPUP
        };
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            PCWSTR(cls.as_ptr()),
            PCWSTR(wide("NetGlass Native").as_ptr()),
            style,
            cfg.x,
            cfg.y,
            cfg.w,
            cfg.h,
            None,
            None,
            Some(windows::Win32::Foundation::HINSTANCE(hinstance.0)),
            None,
        )
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[allow(dead_code)]
pub fn window_rect(hwnd: HWND) -> RECT {
    unsafe {
        let mut r = RECT::default();
        let _ = GetWindowRect(hwnd, &mut r);
        r
    }
}

pub fn cursor_pos() -> POINT {
    unsafe {
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        p
    }
}

#[allow(dead_code)]
pub fn set_pos(hwnd: HWND, x: i32, y: i32) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// WindowFromPoint + identity, for the hit-test evidence.
pub fn describe_at(x: i32, y: i32) -> String {
    unsafe {
        let hwnd = WindowFromPoint(POINT { x, y });
        if hwnd.is_invalid() {
            return format!("({x},{y}) hwnd=null");
        }
        let mut cls = [0u16; 256];
        let n = GetClassNameW(hwnd, &mut cls);
        let class = String::from_utf16_lossy(&cls[..n.max(0) as usize]);
        let mut title = [0u16; 256];
        let tn = GetWindowTextW(hwnd, &mut title);
        let title = String::from_utf16_lossy(&title[..tn.max(0) as usize]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        format!(
            "({x},{y}) hwnd=0x{:X} class={class:?} pid={pid} title={title:?}",
            hwnd.0 as usize
        )
    }
}

/// Screen pixel in physical coordinates (process is per-monitor DPI aware).
pub fn screen_pixel(x: i32, y: i32) -> (u8, u8, u8) {
    unsafe {
        let dc = GetDC(None);
        let c = GetPixel(dc, x, y);
        ReleaseDC(None, dc);
        // COLORREF is 0x00BBGGRR
        let v = c.0;
        (
            (v & 0xFF) as u8,
            ((v >> 8) & 0xFF) as u8,
            ((v >> 16) & 0xFF) as u8,
        )
    }
}

pub fn parse_points(args: &[String], flag: &str) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == flag && i + 1 < args.len() {
            for pair in args[i + 1].split(';') {
                let mut it = pair.split(',');
                if let (Some(a), Some(b)) = (it.next(), it.next()) {
                    if let (Ok(x), Ok(y)) = (a.trim().parse(), b.trim().parse()) {
                        out.push((x, y));
                    }
                }
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

pub const WM_APP_SAMPLE: u32 = 0x8000 + 1;
/// 形态线程 → UI 线程：形态变了（wparam = mode_code）。
pub const WM_APP_MODE: u32 = 0x8000 + 2;
/// 几何线程 → UI 线程：形变中间帧（矩形从 `pending_geometry` 取）。
pub const WM_APP_GEOMETRY: u32 = 0x8000 + 3;
/// DPI 轮询线程 → UI 线程：窗口所在显示器 DPI 变了（wparam = 新 DPI）。
///
/// 为什么不能只靠 `WM_DPICHANGED`：本窗口的位置/尺寸由 `UpdateLayeredWindow`
/// 的 pptDst/psize 决定，跨屏拖动不经过 `SetWindowPos`，系统不一定会发
/// `WM_DPICHANGED`。轮询 `GetDpiForWindow` 是可靠兜底（2 s 一次，成本可忽略），
/// 两条路径最终都进同一个 `App::on_dpi_changed`。
pub const WM_APP_DPI: u32 = 0x8000 + 4;
/// 托盘图标回调（wparam = 鼠标消息，lparam = 屏幕坐标）。
pub const WM_APP_TRAY: u32 = 0x8000 + 5;

pub fn post(raw: isize, msg: u32) {
    unsafe {
        let _ = PostMessageW(Some(HWND(raw as *mut c_void)), msg, WPARAM(0), LPARAM(0));
    }
}

pub fn post_sample(raw: isize) {
    post(raw, WM_APP_SAMPLE);
}

/// 投递 DPI 变化（wparam = 新 DPI，lparam = 0）。
pub fn post_dpi(raw: isize, dpi: u32) {
    unsafe {
        let _ = PostMessageW(
            Some(HWND(raw as *mut c_void)),
            WM_APP_DPI,
            WPARAM(dpi as usize),
            LPARAM(0),
        );
    }
}

const MONITORINFOF_PRIMARY: u32 = 1;

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub struct MonitorInfo {
    pub device: String,
    pub bounds: RECT,
    pub work: RECT,
    pub dpi: u32,
    pub primary: bool,
}

#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayChange {
    pub width: i32,
    pub height: i32,
    pub bpp: u32,
    pub monitors: Vec<MonitorInfo>,
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DpiChange {
    pub dpi: u32,
    pub suggested: RECT,
}

#[allow(dead_code)]
pub fn monitors() -> Vec<MonitorInfo> {
    unsafe extern "system" fn collect(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        if let Some(out) = (data.0 as *mut Vec<MonitorInfo>).as_mut() {
            out.push(monitor_info(h));
        }
        BOOL::from(true)
    }
    let mut out = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut out as *mut _ as isize),
        );
    }
    out
}

#[allow(dead_code)]
pub fn monitor_of_window(hwnd: HWND) -> Option<MonitorInfo> {
    let h = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if h.is_invalid() {
        return None;
    }
    Some(unsafe { monitor_info(h) })
}

#[allow(dead_code)]
pub fn work_area(hwnd: HWND) -> Option<RECT> {
    monitor_of_window(hwnd).map(|m| m.work)
}

#[allow(dead_code)]
pub fn on_display_change(wp: WPARAM, lp: LPARAM) -> DisplayChange {
    let packed = lp.0 as u32;
    DisplayChange {
        width: (packed & 0xFFFF) as i32,
        height: ((packed >> 16) & 0xFFFF) as i32,
        bpp: wp.0 as u32,
        monitors: monitors(),
    }
}

#[allow(dead_code)]
pub fn on_dpi_changed(wp: WPARAM, lp: LPARAM) -> DpiChange {
    let suggested = if lp.0 == 0 {
        RECT::default()
    } else {
        unsafe { *(lp.0 as *const RECT) }
    };
    DpiChange {
        dpi: (wp.0 & 0xFFFF) as u32,
        suggested,
    }
}

unsafe fn monitor_info(h: HMONITOR) -> MonitorInfo {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let _ = GetMonitorInfoW(h, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO);
    let mut dpi = 96;
    let mut dpi_y = 96;
    if GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y).is_err() || dpi == 0 {
        dpi = 96;
    }
    MonitorInfo {
        device: device_id(&info.szDevice),
        bounds: info.monitorInfo.rcMonitor,
        work: info.monitorInfo.rcWork,
        dpi,
        primary: info.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
    }
}

unsafe fn device_id(sz: &[u16; 32]) -> String {
    let mut dd = DISPLAY_DEVICEW {
        cb: std::mem::size_of::<DISPLAY_DEVICEW>() as u32,
        ..Default::default()
    };
    if EnumDisplayDevicesW(PCWSTR(sz.as_ptr()), 0, &mut dd, 0).as_bool() {
        let id = text(&dd.DeviceID);
        if !id.is_empty() {
            return id;
        }
    }
    text(sz)
}

fn text(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}
