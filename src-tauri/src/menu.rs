//! Tray menu drawn on a native layered window: Sui-family tokens, no WebView.
//! All functions run on the main thread, which already pumps messages.

use crate::system;
use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Action {
    ToggleLighting,
    ToggleTest,
    Brightness(u8),
    Settings,
    Dashboard,
    ToggleAutostart,
    Quit,
}

pub struct Model {
    pub light: bool,
    pub status: String,
    /// 0 = paused, 1 = working, 2 = problem.
    pub health: u8,
    pub lighting: bool,
    pub test: bool,
    pub autostart: bool,
    pub brightness: u8,
}

struct Theme {
    surface: u32,
    text: u32,
    /// Alpha of the overlay colour (white on dark, ink on light).
    over: u32,
    line: f32,
    hover: f32,
    off: f32,
    muted: f32,
    accent: u32,
    ok: u32,
    warn: u32,
    danger: u32,
}

const DARK: Theme = Theme { surface: 0x1c1d22, text: 0xffffff, over: 0xffffff, line: 0.14, hover: 0.10, off: 0.16, muted: 0.62, accent: 0x3ba7ff, ok: 0x30d158, warn: 0xffb340, danger: 0xff453a };
const LIGHT: Theme = Theme { surface: 0xffffff, text: 0x14161a, over: 0x0f141e, line: 0.16, hover: 0.07, off: 0.16, muted: 0.64, accent: 0x1b8ff0, ok: 0x1f9d46, warn: 0xb45309, danger: 0xe5362b };

const WIDTH: i32 = 264;
const PAD: i32 = 6;
const ROW: i32 = 34;
const HEADER: i32 = 50;
const SEPARATOR: i32 = 9;
const LEVELS: [u8; 4] = [25, 50, 75, 100];

enum Kind {
    Header,
    Separator,
    Item(&'static str, Option<bool>),
    Levels,
}

struct Open {
    hwnd: HWND,
    model: Model,
    scale: f32,
    size: (i32, i32),
    position: POINT,
    /// Clickable areas in physical pixels.
    hits: Vec<(RECT, Action)>,
    hover: Option<usize>,
    pick: fn(Action),
}

thread_local! {
    static MENU: RefCell<Option<Open>> = const { RefCell::new(None) };
    static CLOSED: RefCell<Option<Instant>> = const { RefCell::new(None) };
}

fn rows() -> Vec<(Kind, Option<Action>)> {
    vec![
        (Kind::Header, None),
        (Kind::Separator, None),
        (Kind::Item("Ambient lighting", Some(false)), Some(Action::ToggleLighting)),
        (Kind::Item("Test pattern", Some(false)), Some(Action::ToggleTest)),
        (Kind::Levels, None),
        (Kind::Separator, None),
        (Kind::Item("Settings", None), Some(Action::Settings)),
        (Kind::Item("Open WLED dashboard", None), Some(Action::Dashboard)),
        (Kind::Item("Start with Windows", Some(false)), Some(Action::ToggleAutostart)),
        (Kind::Separator, None),
        (Kind::Item("Quit StellarLight", None), Some(Action::Quit)),
    ]
}

fn row_height(kind: &Kind) -> i32 {
    match kind {
        Kind::Header => HEADER,
        Kind::Separator => SEPARATOR,
        Kind::Item(..) => ROW,
        Kind::Levels => 62,
    }
}

/// Opens the menu next to the tray icon; a second call closes it.
pub fn show(icon: RECT, model: Model, pick: fn(Action)) {
    if MENU.with(|m| m.borrow().is_some()) {
        return close();
    }
    // Clicking the icon to dismiss first takes focus away; don't reopen right after.
    if CLOSED.with(|c| c.borrow().is_some_and(|t| t.elapsed() < Duration::from_millis(250))) {
        return;
    }
    // SAFETY: standard window creation on the thread that pumps its messages.
    unsafe {
        let center = POINT { x: (icon.left + icon.right) / 2, y: (icon.top + icon.bottom) / 2 };
        let monitor = MonitorFromPoint(center, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let scale = dpi as f32 / 96.0;
        let px = |v: i32| (v as f32 * scale).round() as i32;
        let size = (px(WIDTH), px(rows().iter().map(|r| row_height(&r.0)).sum::<i32>() + PAD * 2));
        let position = place(icon, info.rcWork, size, px(8));

        let Ok(instance) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: w!("StellarLightMenu"),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            ..Default::default()
        };
        RegisterClassW(&class); // fails harmlessly after the first time
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.lpszClassName,
            w!("StellarLight menu"),
            WS_POPUP,
            position.x,
            position.y,
            size.0,
            size.1,
            None,
            None,
            Some(instance.into()),
            None,
        ) else {
            return;
        };
        MENU.with(|m| *m.borrow_mut() = Some(Open { hwnd, model, scale, size, position, hits: Vec::new(), hover: None, pick }));
        paint();
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Above the icon for a bottom taskbar, below for a top one, beside for a side one.
fn place(icon: RECT, work: RECT, (w, h): (i32, i32), gap: i32) -> POINT {
    let cx = (icon.left + icon.right) / 2;
    let cy = (icon.top + icon.bottom) / 2;
    let clamp = |v: i32, lo: i32, hi: i32| v.min(hi).max(lo);
    let mut x = cx - w / 2;
    let mut y = if cy >= (work.top + work.bottom) / 2 { icon.top.min(work.bottom) - h - gap } else { icon.bottom.max(work.top) + gap };
    if cx < work.left {
        (x, y) = (work.left + gap, cy - h / 2);
    } else if cx >= work.right {
        (x, y) = (work.right - w - gap, cy - h / 2);
    }
    POINT { x: clamp(x, work.left + gap, work.right - w - gap), y: clamp(y, work.top + gap, work.bottom - h - gap) }
}

pub fn close() {
    // Take the state first: DestroyWindow re-enters the window procedure.
    if let Some(open) = MENU.with(|m| m.borrow_mut().take()) {
        CLOSED.with(|c| *c.borrow_mut() = Some(Instant::now()));
        // SAFETY: the window belongs to this thread.
        unsafe {
            let _ = DestroyWindow(open.hwnd);
        }
    }
}

fn choose(index: usize) {
    let chosen = MENU.with(|m| m.borrow().as_ref().and_then(|o| o.hits.get(index).map(|h| (h.1, o.pick))));
    if let Some((action, pick)) = chosen {
        close();
        pick(action);
    }
}

fn set_hover(index: Option<usize>) {
    let changed = MENU.with(|m| {
        m.borrow_mut().as_mut().is_some_and(|o| {
            let changed = o.hover != index;
            o.hover = index;
            changed
        })
    });
    if changed {
        paint();
    }
}

fn hit(lparam: LPARAM) -> Option<usize> {
    let p = POINT { x: (lparam.0 & 0xffff) as i16 as i32, y: ((lparam.0 >> 16) & 0xffff) as i16 as i32 };
    MENU.with(|m| {
        m.borrow().as_ref().and_then(|o| {
            o.hits.iter().position(|(r, _)| p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom)
        })
    })
}

fn step(by: isize) {
    let next = MENU.with(|m| {
        m.borrow().as_ref().filter(|o| !o.hits.is_empty()).map(|o| {
            let n = o.hits.len() as isize;
            let from = o.hover.map_or(if by > 0 { -1 } else { 0 }, |h| h as isize);
            (from + by).rem_euclid(n) as usize
        })
    });
    set_hover(next);
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEMOVE => {
            let mut track = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut track);
            set_hover(hit(lparam));
        }
        0x02A3 /* WM_MOUSELEAVE */ => set_hover(None),
        WM_LBUTTONUP => {
            if let Some(i) = hit(lparam) {
                choose(i);
            }
        }
        WM_KEYDOWN => match VIRTUAL_KEY(wparam.0 as u16) {
            VK_ESCAPE => close(),
            VK_DOWN | VK_RIGHT => step(1),
            VK_UP | VK_LEFT => step(-1),
            VK_RETURN | VK_SPACE => {
                if let Some(i) = MENU.with(|m| m.borrow().as_ref().and_then(|o| o.hover)) {
                    choose(i);
                }
            }
            _ => {}
        },
        WM_ACTIVATE if (wparam.0 & 0xffff) as u32 == WA_INACTIVE => close(),
        _ => return DefWindowProcW(hwnd, message, wparam, lparam),
    }
    LRESULT(0)
}

/// 32-bit top-down pixel buffer plus the coverage mask of the rounded card.
struct Canvas<'a> {
    pixels: &'a mut [u32],
    w: i32,
    h: i32,
}

/// Anti-aliased coverage of a rounded rectangle at a pixel centre.
fn coverage(x: i32, y: i32, r: RECT, radius: f32) -> f32 {
    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
    let hw = (r.right - r.left) as f32 / 2.0;
    let hh = (r.bottom - r.top) as f32 / 2.0;
    let radius = radius.min(hw).min(hh);
    let qx = (px - r.left as f32 - hw).abs() - (hw - radius);
    let qy = (py - r.top as f32 - hh).abs() - (hh - radius);
    let distance = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
    (0.5 - distance).clamp(0.0, 1.0)
}

fn mix(under: u32, over: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let a = ((under >> shift) & 0xff) as f32;
        let b = ((over >> shift) & 0xff) as f32;
        ((a + (b - a) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

impl Canvas<'_> {
    fn fill(&mut self, r: RECT, radius: f32, color: u32, alpha: f32) {
        for y in r.top.max(0)..r.bottom.min(self.h) {
            for x in r.left.max(0)..r.right.min(self.w) {
                let p = &mut self.pixels[(y * self.w + x) as usize];
                *p = mix(*p, color, coverage(x, y, r, radius) * alpha);
            }
        }
    }
}

/// 0xRRGGBB to GDI's 0x00BBGGRR.
fn colorref(c: u32) -> COLORREF {
    COLORREF(((c & 0xff) << 16) | (c & 0xff00) | ((c >> 16) & 0xff))
}

struct Label {
    text: String,
    rect: RECT,
    color: u32,
    size: i32,
    bold: bool,
    center: bool,
}

/// Lays out the rows, draws shapes and returns the text still to be drawn.
fn draw(o: &mut Open, t: &Theme, canvas: &mut Canvas) -> Vec<Label> {
    let scale = o.scale;
    let px = |v: i32| (v as f32 * scale).round() as i32;
    let rect = |l: i32, top: i32, r: i32, b: i32| RECT { left: l, top, right: r, bottom: b };
    let muted = mix(t.surface, t.text, t.muted);
    let mut labels = Vec::new();
    o.hits.clear();
    let mut y = px(PAD);
    let (left, right) = (px(PAD), o.size.0 - px(PAD));
    for (kind, action) in rows() {
        let bottom = y + px(row_height(&kind));
        let row = rect(left, y, right, bottom);
        match kind {
            Kind::Header => {
                let dot = [mix(t.surface, t.text, 0.4), t.ok, t.warn][o.model.health.min(2) as usize];
                let cy = y + px(34);
                canvas.fill(rect(left + px(10), cy - px(4), left + px(18), cy + px(4)), px(4) as f32, dot, 1.0);
                labels.push(Label { text: "StellarLight".into(), rect: rect(left + px(10), y + px(5), right, y + px(25)), color: t.text, size: px(15), bold: true, center: false });
                labels.push(Label { text: o.model.status.clone(), rect: rect(left + px(24), y + px(25), right - px(8), y + px(44)), color: muted, size: px(12), bold: false, center: false });
            }
            Kind::Separator => canvas.fill(rect(left + px(8), y + px(4), right - px(8), y + px(4) + px(1).max(1)), 0.0, t.over, t.line),
            Kind::Item(text, toggle) => {
                let Some(action) = action else { continue };
                let index = o.hits.len();
                if o.hover == Some(index) {
                    canvas.fill(row, px(9) as f32, t.over, t.hover);
                }
                let color = if action == Action::Quit { t.danger } else { t.text };
                labels.push(Label { text: text.into(), rect: rect(left + px(10), y, right - px(46), bottom), color, size: px(13), bold: false, center: false });
                if toggle.is_some() {
                    let on = match action {
                        Action::ToggleLighting => o.model.lighting,
                        Action::ToggleTest => o.model.test,
                        _ => o.model.autostart,
                    };
                    let cy = (y + bottom) / 2;
                    let track = rect(right - px(42), cy - px(9), right - px(10), cy + px(9));
                    if on {
                        canvas.fill(track, px(9) as f32, t.accent, 1.0);
                    } else {
                        canvas.fill(track, px(9) as f32, t.over, t.off);
                    }
                    let knob = if on { track.right - px(16) } else { track.left + px(2) };
                    canvas.fill(rect(knob, cy - px(7), knob + px(14), cy + px(7)), px(7) as f32, 0xffffff, 1.0);
                }
                o.hits.push((row, action));
            }
            Kind::Levels => {
                labels.push(Label { text: "Brightness".into(), rect: rect(left + px(10), y + px(2), right, y + px(24)), color: muted, size: px(12), bold: false, center: false });
                let group = rect(left + px(8), y + px(26), right - px(8), y + px(56));
                canvas.fill(group, px(10) as f32, t.over, t.hover * 0.7);
                let each = (group.right - group.left) / LEVELS.len() as i32;
                for (i, level) in LEVELS.into_iter().enumerate() {
                    let cell = rect(group.left + each * i as i32 + px(2), group.top + px(2), group.left + each * (i as i32 + 1) - px(2), group.bottom - px(2));
                    let index = o.hits.len();
                    let selected = o.model.brightness == level;
                    if selected {
                        canvas.fill(cell, px(8) as f32, t.accent, 0.22);
                    }
                    if o.hover == Some(index) {
                        canvas.fill(cell, px(8) as f32, t.over, t.hover);
                    }
                    labels.push(Label { text: format!("{level}%"), rect: cell, color: if selected { t.accent } else { muted }, size: px(12), bold: selected, center: true });
                    o.hits.push((cell, Action::Brightness(level)));
                }
            }
        }
        y = bottom;
    }
    labels
}

/// # Safety
/// `dc` must be a valid memory DC with the bitmap selected.
unsafe fn write(dc: HDC, label: &Label) {
    let font = CreateFontW(
        -label.size,
        0,
        0,
        0,
        if label.bold { 600 } else { 400 },
        0,
        0,
        0,
        DEFAULT_CHARSET,
        OUT_DEFAULT_PRECIS,
        CLIP_DEFAULT_PRECIS,
        ANTIALIASED_QUALITY,
        0,
        w!("Segoe UI Variable Text"),
    );
    let old = SelectObject(dc, font.into());
    SetTextColor(dc, colorref(label.color));
    let mut text: Vec<u16> = label.text.encode_utf16().collect();
    let mut rect = label.rect;
    let align = if label.center { DT_CENTER } else { DT_LEFT };
    DrawTextW(dc, &mut text, &mut rect, align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
    SelectObject(dc, old);
    let _ = DeleteObject(font.into());
}

fn paint() {
    MENU.with(|m| {
        let mut menu = m.borrow_mut();
        let Some(o) = menu.as_mut() else { return };
        let t = if o.model.light { &LIGHT } else { &DARK };
        let (w, h) = o.size;
        // SAFETY: the DIB is w*h pixels, lives until the end of this block, and
        // every GDI object created here is released here.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return;
            };
            let old = SelectObject(dc, bitmap.into());
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize);
            let radius = 14.0 * o.scale;
            let card = RECT { left: 0, top: 0, right: w, bottom: h };
            let inner = RECT { left: 1, top: 1, right: w - 1, bottom: h - 1 };
            pixels.fill(mix(t.surface, t.over, t.line));
            let mut canvas = Canvas { pixels, w, h };
            canvas.fill(inner, radius - 1.0, t.surface, 1.0);
            let labels = draw(o, t, &mut canvas);
            SetBkMode(dc, TRANSPARENT);
            for label in &labels {
                write(dc, label);
            }
            let _ = GdiFlush();
            // Premultiply with the card's coverage; GDI leaves alpha at zero where it drew.
            let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (w * h) as usize);
            for y in 0..h {
                for x in 0..w {
                    let a = coverage(x, y, card, radius);
                    let p = &mut pixels[(y * w + x) as usize];
                    *p = mix(0, *p, a) | (((a * 255.0).round() as u32) << 24);
                }
            }
            let size = SIZE { cx: w, cy: h };
            let origin = POINT::default();
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
            let _ = UpdateLayeredWindow(o.hwnd, None, Some(&o.position), Some(&size), Some(dc), Some(&origin), COLORREF(0), Some(&blend), ULW_ALPHA);
            SelectObject(dc, old);
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
        }
    });
}

/// Resolves the theme setting against the Windows app mode.
pub fn theme_is_light(theme: &str) -> bool {
    theme == "light" || (theme == "system" && system::windows_is_light())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_opens_away_from_the_taskbar_and_stays_on_screen() {
        let work = RECT { left: 0, top: 0, right: 1920, bottom: 1040 };
        let bottom = place(RECT { left: 1880, top: 1048, right: 1904, bottom: 1072 }, work, (264, 400), 8);
        assert_eq!((bottom.x, bottom.y), (1648, 632));
        let left = place(RECT { left: -40, top: 500, right: -16, bottom: 524 }, work, (264, 400), 8);
        assert_eq!(left.x, 8);
    }
}
