//! The always-available parts of the interface: tray icon and menu, notifications, the dictation
//! overlay, the recording badge and the question whether to record a meeting. They run on their own
//! thread with plain Windows messages, so they keep working while the main window is hidden.

use crate::meetings::format_time;
use crate::wide;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CreateBitmap, CreateFontW, CreateRoundRectRgn, CreateSolidBrush,
    DeleteObject, Ellipse, EndPaint, FillRect, GetMonitorInfoW, GetStockObject, HDC, HGDIOBJ,
    InvalidateRect, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint, NULL_PEN, PAINTSTRUCT,
    RoundRect, SelectObject, SetBkMode, SetTextColor, SetWindowRgn, TRANSPARENT, TextOutW,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_NONE, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics,
    HICON, HMENU, HWND_TOPMOST, ICONINFO, IDC_ARROW, KillTimer, LWA_ALPHA, LoadCursorW,
    MA_NOACTIVATE, MF_GRAYED, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SM_CXSMICON, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE,
    SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP, WM_COMMAND,
    WM_CONTEXTMENU, WM_ERASEBKGND, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_PAINT, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Color {
    Accent,
    Busy,
    Idle,
}

impl Color {
    fn rgb(self) -> (u8, u8, u8) {
        match self {
            Color::Accent => (0xe5, 0x48, 0x4d),
            Color::Busy => (0xf5, 0xa5, 0x24),
            Color::Idle => (0x3e, 0x9b, 0x6e),
        }
    }
}

fn colorref((r, g, b): (u8, u8, u8)) -> COLORREF {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

/// Things the rest of the app asks of the shell.
pub enum Command {
    Icon(Color),
    Tooltip(String),
    Notify(String),
    /// Ask on screen whether to record the meeting that started. Right Ctrl answers yes.
    OfferRecording,
    /// Take the question down, saying why for the log. Nothing happens if it isn't up.
    EndOffer(OfferEnd),
    /// Keep every indicator out of screen sharing and screenshots, or let them be captured again.
    Protect(bool),
    /// What the tray menu and the recording badge show about a meeting recording.
    MeetingMenu {
        recording: bool,
        /// You muted the microphone track here.
        muted: bool,
        /// The microphone track is muted because you're muted in Teams.
        teams_muted: bool,
    },
    ShowBars,
    ShowMessage {
        text: String,
        color: Color,
        hide_after_ms: u32,
    },
    HideOverlay,
    ShowBadge,
    HideBadge,
    Remove,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MenuChoice {
    Open,
    ToggleMeeting,
    ToggleMute,
    Quit,
}

/// Why the question whether to record a meeting went away.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum OfferEnd {
    /// Right Ctrl said yes.
    Accepted,
    /// Its close button was clicked.
    Closed,
    /// Nobody answered in time.
    Expired,
    /// The meeting ended, or a recording started some other way.
    Withdrawn,
}

/// How long the question stays up unanswered. The meeting may well go on, and the tray menu still
/// starts a recording then.
pub const OFFER_SHOWN_FOR: Duration = Duration::from_secs(120);

/// The question whether to record a meeting: whether it's up, and since when.
#[derive(Default)]
pub(crate) struct OfferQuestion {
    since: Option<Instant>,
}

impl OfferQuestion {
    /// Put it up, or start its time again if it's up already.
    pub(crate) fn show(&mut self, now: Instant) {
        self.since = Some(now);
        crate::log::info("the recording offer was shown");
    }

    #[cfg(test)]
    pub(crate) fn is_up(&self) -> bool {
        self.since.is_some()
    }

    /// Take it down. Whether it was up, as only then is there anything to do or log.
    pub(crate) fn end(&mut self, how: OfferEnd) -> bool {
        if self.since.take().is_none() {
            return false;
        }
        crate::log::info(match how {
            OfferEnd::Accepted => "the recording offer was accepted",
            OfferEnd::Closed => "the recording offer was closed",
            OfferEnd::Expired => "the recording offer expired",
            OfferEnd::Withdrawn => "the recording offer was withdrawn",
        });
        true
    }

    /// How long it has left to stay up, if it's up.
    pub(crate) fn left(&self, now: Instant) -> Option<Duration> {
        self.since
            .map(|since| OFFER_SHOWN_FOR.saturating_sub(now.saturating_duration_since(since)))
    }

    /// Take it down if it has been up long enough. Whether it went now.
    pub(crate) fn expire(&mut self, now: Instant) -> bool {
        match self.since {
            Some(since) if now.saturating_duration_since(since) >= OFFER_SHOWN_FOR => {
                self.end(OfferEnd::Expired)
            }
            _ => false,
        }
    }
}

const MSG_COMMANDS: u32 = WM_APP + 1;
const MSG_TRAY: u32 = WM_APP + 2;
const TIMER_FRAME: usize = 1;
const TIMER_HIDE: usize = 2;
const TIMER_BADGE: usize = 3;
const TIMER_OFFER: usize = 4;
const MENU_OPEN: usize = 1;
const MENU_MEETING: usize = 2;
const MENU_QUIT: usize = 3;
const MENU_MUTE: usize = 4;
const OVERLAY_SIZE: (i32, i32) = (220, 44);
const BADGE_SIZE: (i32, i32) = (210, 30);
const OFFER_SIZE: (i32, i32) = (500, 56);
/// The close button's width at the question's right end.
const OFFER_CLOSE_WIDTH: i32 = 46;
const OFFER_TITLE: &str = "Teams-Meeting erkannt";
const OFFER_HINT: &str = "Strg rechts drücken, um aufzunehmen, sobald alle zugestimmt haben";
const BARS: usize = 18;

static QUEUE: Mutex<VecDeque<Command>> = Mutex::new(VecDeque::new());
static TRAY_WINDOW: AtomicIsize = AtomicIsize::new(0);
static STATE: Mutex<Option<ShellState>> = Mutex::new(None);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static CHOICES: OnceLock<Sender<MenuChoice>> = OnceLock::new();

struct ShellState {
    tray: HWND,
    overlay: HWND,
    badge: HWND,
    offer: HWND,
    icon: HICON,
    color: Color,
    tooltip: String,
    recording: bool,
    muted: bool,
    teams_muted: bool,
    question: OfferQuestion,
    message: Option<(String, Color)>,
    bars: [f32; BARS],
    level: Arc<AtomicU32>,
    badge_started: Instant,
}

// SAFETY: the window handles are only used on the shell thread, and the mutex serialises access.
unsafe impl Send for ShellState {}

/// The protection most recently asked of the indicators and not yet carried out, for tests, which
/// have no shell running to carry it out.
#[cfg(test)]
pub(crate) fn queued_protection() -> Option<bool> {
    QUEUE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .rev()
        .find_map(|command| match command {
            Command::Protect(on) => Some(*on),
            _ => None,
        })
}

/// The tray's window, for dialogs that need one to belong to. None until the shell has started.
pub fn tray_window() -> Option<isize> {
    Some(TRAY_WINDOW.load(Ordering::Acquire)).filter(|&window| window != 0)
}

/// Whether the question whether to record a meeting is up, for tests.
#[cfg(test)]
pub(crate) fn offer_is_up() -> bool {
    STATE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|state| state.question.is_up())
}

/// Ask the shell to do something. Safe from any thread.
pub fn send(command: Command) {
    QUEUE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push_back(command);
    let window = TRAY_WINDOW.load(Ordering::Acquire);
    if window != 0 {
        // SAFETY: posting to a window that lives as long as the program.
        unsafe { PostMessageW(window as HWND, MSG_COMMANDS, 0, 0) };
    }
}

fn copy_truncated(target: &mut [u16], text: &str) {
    let units: Vec<u16> = text.encode_utf16().take(target.len() - 1).collect();
    target[..units.len()].copy_from_slice(&units);
    target[units.len()] = 0;
}

/// A glyph's lines, in a 256 by 256 frame, as the SVG has them: straight runs as pairs of points, curves
/// as Béziers of three or four, and arcs of a circle by their center, radius and the angles they run
/// between, in degrees clockwise from the right, as y grows downwards.
enum Stroke {
    Line([(f32, f32); 2]),
    Quad([(f32, f32); 3]),
    Curve([(f32, f32); 4]),
    Arc {
        center: (f32, f32),
        radius: f32,
        from: f32,
        to: f32,
    },
}

/// A glyph from assets/: the microphone's head as a filled capsule (the line it runs along and its
/// radius), and lines of the same width.
struct Glyph {
    capsule: [(f32, f32); 2],
    capsule_radius: f32,
    paths: &'static [&'static [Stroke]],
    half_stroke: f32,
}

/// From assets/lokalschrift-glyph.svg: the microphone with its cradle, its stand running on into a
/// wave of writing, and two lines of text beside it.
const GLYPH: Glyph = Glyph {
    capsule: [(95.0, 57.0), (95.0, 94.0)],
    capsule_radius: 14.0,
    paths: &[
        // The cradle, a half circle under the head: M61 91 A34 34 0 0 0 129 91.
        &[Stroke::Arc {
            center: (95.0, 91.0),
            radius: 34.0,
            from: 180.0,
            to: 0.0,
        }],
        &[
            Stroke::Line([(95.0, 125.0), (95.0, 139.0)]),
            Stroke::Curve([(95.0, 139.0), (95.0, 151.0), (108.0, 157.0), (121.0, 151.0)]),
            Stroke::Curve([
                (121.0, 151.0),
                (134.0, 145.0),
                (143.0, 145.0),
                (153.0, 151.0),
            ]),
        ],
        &[Stroke::Line([(169.0, 82.0), (203.0, 82.0)])],
        &[Stroke::Line([(169.0, 112.0), (191.0, 112.0)])],
    ],
    half_stroke: 7.0,
};
/// From assets/lokalschrift-glyph-small.svg, for the smallest sizes: a bigger microphone whose stand
/// turns into a single straight line of text.
const SMALL_GLYPH: Glyph = Glyph {
    capsule: [(106.0, 63.0), (106.0, 99.0)],
    capsule_radius: 16.0,
    paths: &[
        // M67 105 A39 39 0 0 0 145 105.
        &[Stroke::Arc {
            center: (106.0, 105.0),
            radius: 39.0,
            from: 180.0,
            to: 0.0,
        }],
        &[
            Stroke::Line([(106.0, 144.0), (106.0, 163.0)]),
            Stroke::Quad([(106.0, 163.0), (106.0, 174.0), (117.0, 174.0)]),
            Stroke::Line([(117.0, 174.0), (174.0, 174.0)]),
        ],
    ],
    half_stroke: 11.0,
};
/// Up to this many pixels, the small glyph is drawn.
const SMALL_ICON: usize = 24;
/// The thinnest a line may get, in pixels, so the glyph still reads at 16 pixels.
const THINNEST_LINE: f32 = 1.4;

/// The glyph's lines as short straight pieces.
fn glyph_segments(glyph: &Glyph) -> Vec<((f32, f32), (f32, f32))> {
    const STEPS: usize = 16;
    let mut segments = Vec::new();
    let mut follow = |point: &dyn Fn(f32) -> (f32, f32), steps: usize| {
        for step in 0..steps {
            segments.push((
                point(step as f32 / steps as f32),
                point((step + 1) as f32 / steps as f32),
            ));
        }
    };
    for path in glyph.paths.iter() {
        for stroke in path.iter() {
            match *stroke {
                Stroke::Line([a, b]) => {
                    follow(&|t| (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1)), 1)
                }
                Stroke::Quad([p0, p1, p2]) => follow(
                    &|t| {
                        let u = 1.0 - t;
                        let (a, b, c) = (u * u, 2.0 * u * t, t * t);
                        (
                            a * p0.0 + b * p1.0 + c * p2.0,
                            a * p0.1 + b * p1.1 + c * p2.1,
                        )
                    },
                    STEPS,
                ),
                Stroke::Curve([p0, p1, p2, p3]) => follow(
                    &|t| {
                        let u = 1.0 - t;
                        let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                        (
                            a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0,
                            a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1,
                        )
                    },
                    STEPS,
                ),
                Stroke::Arc {
                    center,
                    radius,
                    from,
                    to,
                } => follow(
                    &|t| {
                        let angle = (from + t * (to - from)).to_radians();
                        (
                            center.0 + radius * angle.cos(),
                            center.1 + radius * angle.sin(),
                        )
                    },
                    2 * STEPS,
                ),
            }
        }
    }
    segments
}

fn distance_to_segment((x, y): (f32, f32), (a, b): ((f32, f32), (f32, f32))) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let length = dx * dx + dy * dy;
    let t = if length > 0.0 {
        (((x - a.0) * dx + (y - a.1) * dy) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (px, py) = (a.0 + t * dx, a.1 + t * dy);
    ((x - px).powi(2) + (y - py).powi(2)).sqrt()
}

/// A round icon in the status color with the white glyph, as 32-bit BGRA rows, smoothed at the edges.
pub fn icon_pixels(color: Color, size: usize) -> Vec<u8> {
    let (r, g, b) = color.rgb();
    let frame = 256.0 / size as f32;
    let glyph = if size <= SMALL_ICON {
        &SMALL_GLYPH
    } else {
        &GLYPH
    };
    let half_stroke = glyph.half_stroke.max(THINNEST_LINE * frame / 2.0);
    let segments = glyph_segments(glyph);
    let in_glyph = |point: (f32, f32)| {
        distance_to_segment(point, (glyph.capsule[0], glyph.capsule[1])) <= glyph.capsule_radius
            || segments
                .iter()
                .any(|segment| distance_to_segment(point, *segment) <= half_stroke)
    };
    // Each pixel is looked at in a 4 by 4 grid, for smooth edges at small sizes.
    const GRID: usize = 4;
    let mut pixels = vec![0u8; size * size * 4];
    for py in 0..size {
        for px in 0..size {
            let (mut inside, mut white) = (0usize, 0usize);
            for sy in 0..GRID {
                for sx in 0..GRID {
                    let point = (
                        (px as f32 + (sx as f32 + 0.5) / GRID as f32) * frame,
                        (py as f32 + (sy as f32 + 0.5) / GRID as f32) * frame,
                    );
                    if ((point.0 - 128.0).powi(2) + (point.1 - 128.0).powi(2)).sqrt() > 128.0 {
                        continue;
                    }
                    inside += 1;
                    if in_glyph(point) {
                        white += 1;
                    }
                }
            }
            if inside == 0 {
                continue;
            }
            let mix =
                |channel: u8| ((channel as usize * (inside - white) + 255 * white) / inside) as u8;
            let alpha = (255 * inside / (GRID * GRID)) as u8;
            pixels[(py * size + px) * 4..(py * size + px) * 4 + 4].copy_from_slice(&[
                mix(b),
                mix(g),
                mix(r),
                alpha,
            ]);
        }
    }
    pixels
}

/// An .ico file of the ready icon at the sizes Windows asks for, for the program and its installer.
pub fn icon_file() -> Vec<u8> {
    const SIZES: [usize; 7] = [16, 20, 24, 32, 48, 64, 256];
    let images: Vec<Vec<u8>> = SIZES
        .iter()
        .map(|&size| {
            let pixels = icon_pixels(Color::Idle, size);
            // A bitmap header, the rows bottom up, then an all-clear mask, as .ico files hold them.
            let mask_row = size.div_ceil(32) * 4;
            let mut image = Vec::new();
            image.extend_from_slice(&40u32.to_le_bytes());
            image.extend_from_slice(&(size as i32).to_le_bytes());
            image.extend_from_slice(&(2 * size as i32).to_le_bytes());
            image.extend_from_slice(&1u16.to_le_bytes());
            image.extend_from_slice(&32u16.to_le_bytes());
            image.extend_from_slice(&[0u8; 24]);
            for row in (0..size).rev() {
                image.extend_from_slice(&pixels[row * size * 4..(row + 1) * size * 4]);
            }
            image.extend(std::iter::repeat_n(0u8, mask_row * size));
            image
        })
        .collect();
    let mut file = Vec::new();
    file.extend_from_slice(&[0, 0, 1, 0]);
    file.extend_from_slice(&(SIZES.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * SIZES.len();
    for (&size, image) in SIZES.iter().zip(&images) {
        let side = if size >= 256 { 0 } else { size as u8 };
        file.extend_from_slice(&[side, side, 0, 0]);
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&32u16.to_le_bytes());
        file.extend_from_slice(&(image.len() as u32).to_le_bytes());
        file.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += image.len();
    }
    for image in images {
        file.extend_from_slice(&image);
    }
    file
}

/// The size Windows shows icons beside the clock at: 16 pixels at 100 % scaling, 24 at 150 %. Drawn at
/// that size, so the small glyph gets there rather than a shrunken large one.
fn tray_icon_size() -> usize {
    // SAFETY: no pointers are involved.
    let size = unsafe { GetSystemMetrics(SM_CXSMICON) };
    (size.max(0) as usize).clamp(16, 64)
}

/// The rows a one-bit-per-pixel mask needs, each padded to 16 bits as CreateBitmap expects.
fn mask_bytes(size: usize) -> usize {
    size.div_ceil(16) * 2 * size
}

fn make_icon(color: Color) -> HICON {
    let size = tray_icon_size();
    let pixels = icon_pixels(color, size);
    let mask = vec![0u8; mask_bytes(size)];
    let side = size as i32;
    // SAFETY: the buffers match the sizes given, and the bitmaps can be freed once the icon exists.
    unsafe {
        let color_bitmap = CreateBitmap(side, side, 1, 32, pixels.as_ptr().cast());
        let mask_bitmap = CreateBitmap(side, side, 1, 1, mask.as_ptr().cast());
        let info = ICONINFO {
            fIcon: 1,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bitmap,
            hbmColor: color_bitmap,
        };
        let icon = CreateIconIndirect(&info);
        DeleteObject(color_bitmap as HGDIOBJ);
        DeleteObject(mask_bitmap as HGDIOBJ);
        icon
    }
}

fn tray_data(state: &ShellState, flags: u32) -> NOTIFYICONDATAW {
    // SAFETY: an all-zero NOTIFYICONDATAW is valid, and the fields used are set below.
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = state.tray;
    data.uID = 1;
    data.uFlags = flags;
    data.uCallbackMessage = MSG_TRAY;
    data.hIcon = state.icon;
    copy_truncated(&mut data.szTip, &state.tooltip);
    data
}

fn add_tray_icon(state: &ShellState) {
    let data = tray_data(state, NIF_ICON | NIF_MESSAGE | NIF_TIP);
    // SAFETY: `data` is fully initialised.
    unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
}

fn cursor_monitor_area() -> RECT {
    // SAFETY: the structures are valid for the calls.
    unsafe {
        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTOPRIMARY);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        info.rcWork
    }
}

fn primary_area() -> RECT {
    // SAFETY: the structures are valid for the calls.
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(monitor, &mut info);
        info.rcWork
    }
}

fn show_at(window: HWND, x: i32, y: i32) {
    // SAFETY: the window belongs to this thread.
    unsafe {
        SetWindowPos(
            window,
            HWND_TOPMOST,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOACTIVATE,
        );
        ShowWindow(window, SW_SHOWNOACTIVATE);
        InvalidateRect(window, std::ptr::null(), 0);
    }
}

fn place_overlay(state: &ShellState) {
    let area = cursor_monitor_area();
    show_at(
        state.overlay,
        (area.left + area.right - OVERLAY_SIZE.0) / 2,
        area.bottom - OVERLAY_SIZE.1 - 32,
    );
}

fn notify(state: &ShellState, text: &str) {
    let mut data = tray_data(state, NIF_INFO);
    data.dwInfoFlags = NIIF_NONE;
    copy_truncated(&mut data.szInfoTitle, "Lokalschrift");
    copy_truncated(&mut data.szInfo, text);
    // SAFETY: `data` is fully initialised.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
}

fn apply(state: &mut ShellState, command: Command) {
    // SAFETY: the windows belong to this thread, and the structures are valid for each call.
    unsafe {
        match command {
            Command::Icon(color) => {
                if color != state.color {
                    let old = state.icon;
                    state.icon = make_icon(color);
                    state.color = color;
                    let data = tray_data(state, NIF_ICON);
                    Shell_NotifyIconW(NIM_MODIFY, &data);
                    DestroyIcon(old);
                }
            }
            Command::Tooltip(text) => {
                state.tooltip = text;
                let data = tray_data(state, NIF_TIP);
                Shell_NotifyIconW(NIM_MODIFY, &data);
            }
            Command::Notify(text) => notify(state, &text),
            Command::OfferRecording => {
                state.question.show(Instant::now());
                crate::hotkey::set_asking(true);
                let area = cursor_monitor_area();
                // Just above where the dictation overlay shows, so the two never cover each other.
                show_at(
                    state.offer,
                    (area.left + area.right - OFFER_SIZE.0) / 2,
                    area.bottom - 32 - OVERLAY_SIZE.1 - 12 - OFFER_SIZE.1,
                );
                // One wakeup when its time is up, restarted if it was up already.
                SetTimer(
                    state.offer,
                    TIMER_OFFER,
                    OFFER_SHOWN_FOR.as_millis() as u32,
                    None,
                );
            }
            Command::EndOffer(how) => end_offer(state, how),
            Command::Protect(on) => {
                if !protect_indicators(&[state.overlay, state.badge, state.offer], on) {
                    notify(
                        state,
                        "Windows konnte die Einblendungen von Lokalschrift nicht aus dem Bildschirmteilen heraushalten. Andere in einem Anruf sehen sie womöglich, etwa die Aufnahmeanzeige. Teile deshalb besser nur ein einzelnes Fenster statt des ganzen Bildschirms.",
                    );
                }
            }
            Command::MeetingMenu {
                recording,
                muted,
                teams_muted,
            } => {
                state.recording = recording;
                state.muted = muted;
                state.teams_muted = teams_muted;
                InvalidateRect(state.badge, std::ptr::null(), 0);
            }
            Command::ShowBars => {
                KillTimer(state.overlay, TIMER_HIDE);
                state.message = None;
                state.bars = [0.0; BARS];
                place_overlay(state);
                SetTimer(state.overlay, TIMER_FRAME, 33, None);
            }
            Command::ShowMessage {
                text,
                color,
                hide_after_ms,
            } => {
                KillTimer(state.overlay, TIMER_FRAME);
                KillTimer(state.overlay, TIMER_HIDE);
                state.message = Some((text, color));
                place_overlay(state);
                if hide_after_ms > 0 {
                    SetTimer(state.overlay, TIMER_HIDE, hide_after_ms, None);
                }
            }
            Command::HideOverlay => {
                KillTimer(state.overlay, TIMER_FRAME);
                KillTimer(state.overlay, TIMER_HIDE);
                ShowWindow(state.overlay, SW_HIDE);
            }
            Command::ShowBadge => {
                state.badge_started = Instant::now();
                let area = primary_area();
                show_at(
                    state.badge,
                    (area.left + area.right - BADGE_SIZE.0) / 2,
                    area.top + 8,
                );
                SetTimer(state.badge, TIMER_BADGE, 1000, None);
            }
            Command::HideBadge => {
                KillTimer(state.badge, TIMER_BADGE);
                ShowWindow(state.badge, SW_HIDE);
            }
            Command::Remove => {
                let data = tray_data(state, 0);
                Shell_NotifyIconW(NIM_DELETE, &data);
            }
        }
    }
}

fn end_offer(state: &mut ShellState, how: OfferEnd) {
    if state.question.end(how) {
        hide_offer(state);
    }
}

fn hide_offer(state: &ShellState) {
    crate::hotkey::set_asking(false);
    // SAFETY: the window belongs to this thread.
    unsafe {
        KillTimer(state.offer, TIMER_OFFER);
        ShowWindow(state.offer, SW_HIDE);
    }
}

fn show_menu(tray: HWND, recording: bool, muted: bool, teams_muted: bool) {
    // SAFETY: the menu is created and destroyed here, and the window belongs to this thread.
    unsafe {
        let menu: HMENU = CreatePopupMenu();
        AppendMenuW(
            menu,
            MF_STRING,
            MENU_OPEN,
            wide("Lokalschrift öffnen").as_ptr(),
        );
        let label = if recording {
            "Aufnahme beenden"
        } else {
            "Meeting aufnehmen"
        };
        AppendMenuW(menu, MF_STRING, MENU_MEETING, wide(label).as_ptr());
        if recording {
            AppendMenuW(menu, MF_STRING, MENU_MUTE, wide(mute_label(muted)).as_ptr());
            if teams_muted && !muted {
                AppendMenuW(
                    menu,
                    MF_STRING | MF_GRAYED,
                    0,
                    wide("In Teams stummgeschaltet").as_ptr(),
                );
            }
        }
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, MENU_QUIT, wide("Beenden").as_ptr());
        let mut point = POINT { x: 0, y: 0 };
        GetCursorPos(&mut point);
        SetForegroundWindow(tray);
        let choice = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            0,
            tray,
            std::ptr::null(),
        );
        DestroyMenu(menu);
        let choice = match choice as usize {
            MENU_OPEN => Some(MenuChoice::Open),
            MENU_MEETING => Some(MenuChoice::ToggleMeeting),
            MENU_QUIT => Some(MenuChoice::Quit),
            MENU_MUTE => Some(MenuChoice::ToggleMute),
            _ => None,
        };
        if let (Some(choice), Some(sender)) = (choice, CHOICES.get()) {
            let _ = sender.send(choice);
        }
    }
}

/// What the menu offers for the microphone during a meeting recording.
pub fn mute_label(muted: bool) -> &'static str {
    if muted {
        "Mikrofon wieder aufnehmen"
    } else {
        "Mikrofon stummschalten"
    }
}

/// The recording badge's text: a muted microphone replaces the usual words, so it's seen at a glance.
fn badge_text(muted: bool, teams_muted: bool, elapsed: &str) -> String {
    if muted {
        format!("Mikrofon stumm  {elapsed}")
    } else if teams_muted {
        format!("In Teams stumm  {elapsed}")
    } else {
        format!("Meeting-Aufnahme  {elapsed}")
    }
}

/// What every indicator starts from: the dark background and a status dot this far from the left,
/// centered vertically. Leaves no pen selected, so shapes drawn next have no outline.
fn draw_pill(dc: HDC, size: (i32, i32), dot_left: i32, dot: Color) {
    // SAFETY: the brushes are created and released within this call.
    unsafe {
        let background = CreateSolidBrush(colorref((24, 24, 27)));
        let rect = RECT {
            left: 0,
            top: 0,
            right: size.0,
            bottom: size.1,
        };
        FillRect(dc, &rect, background);
        DeleteObject(background as HGDIOBJ);
        SelectObject(dc, GetStockObject(NULL_PEN));
        let brush = CreateSolidBrush(colorref(dot.rgb()));
        let previous = SelectObject(dc, brush as HGDIOBJ);
        Ellipse(dc, dot_left, size.1 / 2 - 5, dot_left + 10, size.1 / 2 + 5);
        SelectObject(dc, previous);
        DeleteObject(brush as HGDIOBJ);
    }
}

fn paint_overlay(window: HWND, state: &ShellState) {
    // SAFETY: paint resources are created and released within this call.
    unsafe {
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(window, &mut paint);
        let color = state.message.as_ref().map_or(Color::Accent, |m| m.1);
        draw_pill(dc, OVERLAY_SIZE, 16, color);
        if let Some((text, _)) = &state.message {
            draw_text(dc, text, 36, OVERLAY_SIZE.1);
        } else {
            let white = CreateSolidBrush(colorref((255, 255, 255)));
            let previous = SelectObject(dc, white as HGDIOBJ);
            for (i, value) in state.bars.iter().enumerate() {
                let height = 3 + (value * (OVERLAY_SIZE.1 - 18) as f32) as i32;
                let x = 38 + (i as f32 * 9.5) as i32;
                let y = (OVERLAY_SIZE.1 - height) / 2;
                RoundRect(dc, x, y, x + 5, y + height, 5, 5);
            }
            SelectObject(dc, previous);
            DeleteObject(white as HGDIOBJ);
        }
        EndPaint(window, &paint);
    }
}

fn paint_badge(window: HWND, state: &ShellState) {
    // SAFETY: paint resources are created and released within this call.
    unsafe {
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(window, &mut paint);
        let color = if state.muted || state.teams_muted {
            Color::Busy
        } else {
            Color::Accent
        };
        draw_pill(dc, BADGE_SIZE, 12, color);
        let elapsed = format_time(state.badge_started.elapsed().as_secs_f64());
        draw_text(
            dc,
            &badge_text(state.muted, state.teams_muted, &elapsed),
            30,
            BADGE_SIZE.1,
        );
        EndPaint(window, &paint);
    }
}

/// Whether a click this far from the question's left edge is on its close button.
fn offer_close_hit(x: i32) -> bool {
    (OFFER_SIZE.0 - OFFER_CLOSE_WIDTH..OFFER_SIZE.0).contains(&x)
}

fn paint_offer(window: HWND) {
    // SAFETY: the paint structure is valid, and the drawing is done before the paint ends.
    unsafe {
        let mut paint: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(window, &mut paint);
        draw_offer(dc);
        EndPaint(window, &paint);
    }
}

/// The question: a red dot, what was noticed, how to answer, and a close button at the right end.
fn draw_offer(dc: HDC) {
    draw_pill(dc, OFFER_SIZE, 20, Color::Accent);
    draw_text_at(dc, OFFER_TITLE, 40, 9, 15, 600, (255, 255, 255));
    draw_text_at(dc, OFFER_HINT, 40, 29, 13, 400, (212, 212, 216));
    draw_text_at(
        dc,
        "✕",
        OFFER_SIZE.0 - OFFER_CLOSE_WIDTH + 12,
        (OFFER_SIZE.1 - 20) / 2,
        15,
        400,
        (212, 212, 216),
    );
}

/// The question as drawn, as 32-bit BGRA rows with the corners left clear, for looking at it.
#[cfg(test)]
pub(crate) fn offer_pixels() -> (u32, u32, Vec<u8>) {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, GdiFlush,
    };
    let (width, height) = OFFER_SIZE;
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    // SAFETY: the bitmap is made for this call with the size it is read back at, and every object is
    // released before returning.
    unsafe {
        let dc = CreateCompatibleDC(std::ptr::null_mut());
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            // Negative, so the rows run from the top as the image's do.
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(
            dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        if !bitmap.is_null() && !bits.is_null() {
            let previous = SelectObject(dc, bitmap as HGDIOBJ);
            draw_offer(dc);
            GdiFlush();
            std::ptr::copy_nonoverlapping(bits.cast::<u8>(), pixels.as_mut_ptr(), pixels.len());
            SelectObject(dc, previous);
            DeleteObject(bitmap as HGDIOBJ);
        }
        DeleteDC(dc);
    }
    // GDI leaves alpha alone, so the pill's shape is filled in here, as its window region cuts it.
    let radius = height as f32 / 2.0;
    for y in 0..height {
        for x in 0..width {
            let cx = (x as f32 + 0.5).clamp(radius, width as f32 - radius);
            let inside = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - radius).powi(2)).sqrt()
                <= radius;
            pixels[((y * width + x) * 4 + 3) as usize] = if inside { 255 } else { 0 };
        }
    }
    (width as u32, height as u32, pixels)
}

fn draw_text(dc: HDC, text: &str, x: i32, height: i32) {
    draw_text_at(dc, text, x, (height - 18) / 2, 14, 400, (255, 255, 255));
}

fn draw_text_at(dc: HDC, text: &str, x: i32, y: i32, size: i32, weight: i32, color: (u8, u8, u8)) {
    let units: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: the font is created and released here, and the text buffer is valid for the call.
    unsafe {
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            1,
            0,
            0,
            CLEARTYPE_QUALITY as u32,
            0,
            wide("Segoe UI").as_ptr(),
        );
        let previous = SelectObject(dc, font as HGDIOBJ);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, colorref(color));
        TextOutW(dc, x, y, units.as_ptr(), units.len() as i32);
        SelectObject(dc, previous);
        DeleteObject(font as HGDIOBJ);
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Showing or moving a window makes Windows call straight back in here while a command still
    // holds the lock. Those nested messages only need the default handling.
    let mut guard = match STATE.try_lock() {
        Ok(guard) => guard,
        Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => {
            // SAFETY: passing the same arguments to the default handler.
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
    };
    if let Some(state) = guard.as_mut() {
        match message {
            MSG_COMMANDS => {
                loop {
                    let next = QUEUE.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
                    let Some(command) = next else { break };
                    apply(state, command);
                }
                return 0;
            }
            MSG_TRAY => {
                match lparam as u32 {
                    WM_LBUTTONUP => {
                        if let Some(sender) = CHOICES.get() {
                            let _ = sender.send(MenuChoice::Open);
                        }
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        let (tray, recording, muted, teams_muted) =
                            (state.tray, state.recording, state.muted, state.teams_muted);
                        drop(guard);
                        show_menu(tray, recording, muted, teams_muted);
                    }
                    _ => {}
                }
                return 0;
            }
            WM_TIMER => {
                if wparam == TIMER_FRAME {
                    let level = f32::from_bits(state.level.load(Ordering::Relaxed));
                    state.bars.rotate_left(1);
                    state.bars[BARS - 1] = level;
                    // SAFETY: the window belongs to this thread.
                    unsafe { InvalidateRect(window, std::ptr::null(), 0) };
                } else if wparam == TIMER_HIDE {
                    apply(state, Command::HideOverlay);
                } else if wparam == TIMER_BADGE {
                    // SAFETY: the window belongs to this thread.
                    unsafe { InvalidateRect(window, std::ptr::null(), 0) };
                } else if wparam == TIMER_OFFER {
                    let now = Instant::now();
                    if state.question.expire(now) {
                        hide_offer(state);
                    } else if let Some(left) = state.question.left(now) {
                        // Windows rounds timers to its tick, so this one can come a little early. It
                        // waits out the rest rather than another full two minutes.
                        // SAFETY: the window belongs to this thread.
                        unsafe { SetTimer(window, TIMER_OFFER, left.as_millis() as u32 + 1, None) };
                    }
                }
                return 0;
            }
            // Clicking the question mustn't take the keyboard from the meeting.
            WM_MOUSEACTIVATE if window == state.offer => return MA_NOACTIVATE as LRESULT,
            WM_LBUTTONUP if window == state.offer => {
                let x = i32::from((lparam & 0xffff) as u16 as i16);
                if offer_close_hit(x) {
                    end_offer(state, OfferEnd::Closed);
                }
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                if window == state.offer {
                    paint_offer(window);
                    return 0;
                }
                if window == state.overlay {
                    paint_overlay(window, state);
                    return 0;
                }
                if window == state.badge {
                    paint_badge(window, state);
                    return 0;
                }
            }
            WM_COMMAND => return 0,
            other if other == TASKBAR_CREATED.load(Ordering::Relaxed) && other != 0 => {
                // Explorer restarted, which removes every tray icon.
                add_tray_icon(state);
                return 0;
            }
            _ => {}
        }
    }
    // SAFETY: passing the same arguments to the default handler.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn register_class(name: &[u16]) -> bool {
    // SAFETY: the class structure and name are valid for the call.
    unsafe {
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(std::ptr::null()),
            hIcon: std::ptr::null_mut(),
            // The question can be clicked, and needs a pointer over it.
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: name.as_ptr(),
        };
        RegisterClassW(&class) != 0
    }
}

/// A floating pill that never takes keyboard focus. Clicks pass through it unless it's `clickable`.
fn create_pill(class: &[u16], size: (i32, i32), clickable: bool) -> HWND {
    let mut style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    if !clickable {
        style |= WS_EX_TRANSPARENT;
    }
    // SAFETY: the class is registered, and the styles make this a window that never takes keyboard
    // focus.
    unsafe {
        let window = CreateWindowExW(
            style,
            class.as_ptr(),
            wide("Lokalschrift indicator").as_ptr(),
            WS_POPUP,
            0,
            0,
            size.0,
            size.1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        SetLayeredWindowAttributes(window, 0, 235, LWA_ALPHA);
        let region = CreateRoundRectRgn(0, 0, size.0 + 1, size.1 + 1, size.1, size.1);
        SetWindowRgn(window, region, 1);
        window
    }
}

/// Whether Windows lets this build create its interface windows, for checking this build works.
pub fn windows_can_be_created() -> bool {
    let class = wide("lokalschrift-shell-check");
    if !register_class(&class) {
        return false;
    }
    let window = create_pill(&class, BADGE_SIZE, false);
    if window.is_null() {
        return false;
    }
    // SAFETY: the window was just created on this thread.
    unsafe { DestroyWindow(window) };
    true
}

/// The floating windows: the dictation overlay, the recording badge and the question.
fn create_indicators(class: &[u16]) -> [HWND; 3] {
    [
        create_pill(class, OVERLAY_SIZE, false),
        create_pill(class, BADGE_SIZE, false),
        create_pill(class, OFFER_SIZE, true),
    ]
}

/// Keep the floating windows out of screen sharing, as the main window is. What they show, such as a
/// meeting being recorded, is nobody else's business either. Whether Windows did so for all of them.
fn protect_indicators(windows: &[HWND], on: bool) -> bool {
    let mut all = true;
    for &window in windows {
        if let Err(error) = crate::protect::set_protected(window as isize, on) {
            crate::log::warn(&format!(
                "couldn't change an indicator's protection: {error}"
            ));
            all = false;
        }
    }
    all
}

/// Start the shell. `level` is the microphone loudness the overlay shows.
pub fn start(level: Arc<AtomicU32>, tooltip: &str, choices: Sender<MenuChoice>) {
    let _ = CHOICES.set(choices);
    let tooltip = tooltip.to_string();
    let _ = std::thread::Builder::new()
        .name("shell".into())
        .spawn(move || {
            let class = wide("lokalschrift-shell");
            if !register_class(&class) {
                crate::log::error("couldn't register the interface windows");
                return;
            }
            // SAFETY: the class is registered, and message structures are valid for each call.
            unsafe {
                TASKBAR_CREATED.store(
                    RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                    Ordering::Relaxed,
                );
                let tray = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class.as_ptr(),
                    wide("Lokalschrift tray").as_ptr(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::null(),
                );
                let indicators = create_indicators(&class);
                // Protected from the start, as the setting is until turned off. A Protect command
                // follows once the setting has been read.
                // The Protect command tries again and says so if Windows won't.
                let _ = protect_indicators(&indicators, true);
                let [overlay, badge, offer] = indicators;
                let state = ShellState {
                    tray,
                    overlay,
                    badge,
                    offer,
                    icon: make_icon(Color::Busy),
                    color: Color::Busy,
                    tooltip,
                    recording: false,
                    muted: false,
                    teams_muted: false,
                    question: OfferQuestion::default(),
                    message: None,
                    bars: [0.0; BARS],
                    level,
                    badge_started: Instant::now(),
                };
                add_tray_icon(&state);
                *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(state);
                TRAY_WINDOW.store(tray as isize, Ordering::Release);
                PostMessageW(tray, MSG_COMMANDS, 0, 0);
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_muted_microphone_shows_on_the_badge_and_in_the_menu() {
        assert_eq!(badge_text(false, false, "1:05"), "Meeting-Aufnahme  1:05");
        assert_eq!(badge_text(true, false, "1:05"), "Mikrofon stumm  1:05");
        assert_eq!(badge_text(true, true, "1:05"), "Mikrofon stumm  1:05");
        assert_eq!(badge_text(false, true, "1:05"), "In Teams stumm  1:05");
        assert_eq!(mute_label(false), "Mikrofon stummschalten");
        assert_eq!(mute_label(true), "Mikrofon wieder aufnehmen");
    }

    #[test]
    fn the_question_goes_after_two_minutes_unanswered() {
        let start = Instant::now();
        let mut question = OfferQuestion::default();
        assert!(!question.expire(start + OFFER_SHOWN_FOR));
        question.show(start);
        assert!(question.is_up());
        assert!(!question.expire(start + Duration::from_secs(119)));
        assert!(question.is_up());
        assert_eq!(
            question.left(start + Duration::from_secs(119)),
            Some(Duration::from_secs(1))
        );
        assert!(question.expire(start + Duration::from_secs(120)));
        assert!(!question.is_up());
        assert_eq!(question.left(start + Duration::from_secs(120)), None);
        // Gone once, and only once.
        assert!(!question.expire(start + Duration::from_secs(121)));
        assert!(!question.end(OfferEnd::Withdrawn));
    }

    #[test]
    fn a_new_meeting_starts_the_questions_time_again() {
        let start = Instant::now();
        let mut question = OfferQuestion::default();
        question.show(start);
        question.show(start + Duration::from_secs(100));
        assert!(!question.expire(start + Duration::from_secs(150)));
        assert!(question.expire(start + Duration::from_secs(220)));
    }

    #[test]
    fn the_question_ends_only_once_whatever_ends_it() {
        for how in [
            OfferEnd::Accepted,
            OfferEnd::Closed,
            OfferEnd::Expired,
            OfferEnd::Withdrawn,
        ] {
            let mut question = OfferQuestion::default();
            assert!(!question.end(how));
            question.show(Instant::now());
            assert!(question.end(how));
            assert!(!question.end(OfferEnd::Withdrawn));
            assert!(!question.is_up());
        }
    }

    #[test]
    fn only_the_close_button_closes_the_question() {
        assert!(offer_close_hit(OFFER_SIZE.0 - 10));
        assert!(offer_close_hit(OFFER_SIZE.0 - OFFER_CLOSE_WIDTH));
        assert!(!offer_close_hit(OFFER_SIZE.0 - OFFER_CLOSE_WIDTH - 1));
        assert!(!offer_close_hit(60));
        assert!(!offer_close_hit(OFFER_SIZE.0));
    }

    #[test]
    fn every_indicator_stays_out_of_screen_sharing_until_turned_off() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
        };
        let class = wide("lokalschrift-shell-protect-test");
        assert!(register_class(&class));
        let indicators = create_indicators(&class);
        let affinity = |window: HWND| {
            let mut value = 0;
            // SAFETY: the window was created on this thread and is still there.
            assert_ne!(unsafe { GetWindowDisplayAffinity(window, &mut value) }, 0);
            value
        };
        assert!(protect_indicators(&indicators, true));
        for window in indicators {
            assert_eq!(affinity(window), WDA_EXCLUDEFROMCAPTURE);
        }
        assert!(protect_indicators(&indicators, false));
        for window in indicators {
            assert_eq!(affinity(window), WDA_NONE);
            // SAFETY: the window was created on this thread.
            unsafe { DestroyWindow(window) };
        }
    }

    #[test]
    fn the_question_is_drawn_as_a_dark_pill_with_its_text() {
        let (width, height, pixels) = offer_pixels();
        let at = |x: u32, y: u32| &pixels[((y * width + x) * 4) as usize..][..4];
        // Clear outside the rounded ends, dark inside.
        assert_eq!(at(0, 0)[3], 0);
        assert_eq!(at(width / 2, 2), &[27, 24, 24, 255]);
        // The red dot.
        assert_eq!(at(25, height / 2), &[0x4d, 0x48, 0xe5, 255]);
        // Some of the text is light.
        let light = pixels.chunks(4).filter(|pixel| pixel[1] > 150).count();
        assert!(light > 200, "{light} light pixels");
    }

    #[test]
    fn icon_is_round_with_the_white_glyph() {
        let pixels = icon_pixels(Color::Idle, 64);
        let at = |x: usize, y: usize| &pixels[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
        // Outside the circle.
        assert_eq!(at(0, 0), &[0, 0, 0, 0]);
        // The microphone's head.
        assert_eq!(at(23, 18), &[255, 255, 255, 255]);
        // The status color beside it.
        assert_eq!(at(10, 32), &[0x6e, 0x9b, 0x3e, 255]);
        // A line of text.
        assert_eq!(at(46, 20), &[255, 255, 255, 255]);
    }

    #[test]
    fn the_smallest_sizes_draw_the_small_glyph() {
        let pixels = icon_pixels(Color::Idle, 16);
        let at = |x: usize, y: usize| &pixels[(y * 16 + x) * 4..(y * 16 + x) * 4 + 4];
        // The small glyph's single line of text, where the large glyph has only the status color. It is
        // narrower than a pixel row there, so mostly white.
        assert!(
            at(9, 10)[..3].iter().all(|&channel| channel > 200),
            "{:?}",
            at(9, 10)
        );
        let large = icon_pixels(Color::Idle, 32);
        let at = |x: usize, y: usize| &large[(y * 32 + x) * 4..(y * 32 + x) * 4 + 4];
        assert_eq!(at(19, 21), &[0x6e, 0x9b, 0x3e, 255]);
    }

    #[test]
    fn a_mask_row_is_padded_to_16_bits() {
        assert_eq!(mask_bytes(16), 32);
        assert_eq!(mask_bytes(20), 80);
        assert_eq!(mask_bytes(24), 96);
        assert_eq!(mask_bytes(32), 128);
    }

    #[test]
    fn the_lines_stay_visible_at_the_smallest_size() {
        let pixels = icon_pixels(Color::Idle, 16);
        let white = pixels
            .chunks(4)
            .filter(|pixel| pixel[0] > 200 && pixel[1] > 200 && pixel[2] > 200)
            .count();
        assert!(white >= 20, "{white} white pixels");
    }

    #[test]
    fn the_icon_file_holds_every_size() {
        let file = icon_file();
        assert_eq!(&file[..4], &[0, 0, 1, 0]);
        assert_eq!(u16::from_le_bytes([file[4], file[5]]), 7);
        // The last entry's data runs to the end of the file.
        let entry = 6 + 16 * 6;
        let size = u32::from_le_bytes(file[entry + 8..entry + 12].try_into().unwrap()) as usize;
        let offset = u32::from_le_bytes(file[entry + 12..entry + 16].try_into().unwrap()) as usize;
        assert_eq!(offset + size, file.len());
    }

    /// Writes the .ico file the build embeds: run when the glyph changes.
    #[test]
    #[ignore = "writes assets/lokalschrift.ico, or ICON_FILE"]
    fn write_the_icon_file() {
        let path = std::env::var("ICON_FILE").unwrap_or_else(|_| "assets/lokalschrift.ico".into());
        std::fs::write(path, icon_file()).unwrap();
    }

    /// Draws the three states at several sizes as raw BGRA files, for looking at them.
    #[test]
    #[ignore = "writes images to ICON_PREVIEW_DIR"]
    fn draw_the_icons() {
        let folder = std::path::PathBuf::from(std::env::var("ICON_PREVIEW_DIR").unwrap());
        std::fs::create_dir_all(&folder).unwrap();
        for (color, name) in [
            (Color::Idle, "bereit"),
            (Color::Busy, "beschaeftigt"),
            (Color::Accent, "aufnahme"),
        ] {
            for size in [16, 32, 256] {
                std::fs::write(
                    folder.join(format!("{name}-{size}.bgra")),
                    icon_pixels(color, size),
                )
                .unwrap();
            }
        }
    }
}
