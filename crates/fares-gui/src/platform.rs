//! Windows integration: the global shortcut, placing the menu window at the
//! cursor, and reading the file selected in Explorer.

use std::cell::Cell;
use std::time::Duration;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};

use eframe::egui;
use windows::core::{w, Interface, PWSTR, VARIANT};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DwmFlush, DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER,
    CAPTUREBLT, DIB_RGB_COLORS, MONITORINFO, MONITOR_DEFAULTTONEAREST, SRCCOPY,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IDispatch, IServiceProvider,
    CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    CreateMutexW, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_LWIN,
    VK_MENU, VK_RBUTTON, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_Screenshots, IFolderView2, IShellBrowser, IShellWindows, SHGetKnownFolderPath,
    SID_STopLevelBrowser, ShellWindows, KF_FLAG_CREATE,
    SIGDN_FILESYSPATH, SWC_DESKTOP, SWFO_NEEDDISPATCH,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::nav::{self, Nav};
use crate::settings;
use crate::shortcut::{Button, Shortcut, Shortcuts};

const HOTKEY_MENU: i32 = 1;
const HOTKEY_ESCAPE: i32 = 2;
const HOTKEY_BACK: i32 = 4;
/// The keys of the open ring, from here on
const HOTKEY_RING: i32 = 100;
/// Beyond any monitor layout.
const OFFSCREEN: i32 = -30000;
/// Thread messages, sent only to our own listener thread.
const MSG_TRIGGER: u32 = WM_APP + 1;
const MSG_HIDDEN: u32 = WM_APP + 2;
const MSG_BACK: u32 = WM_APP + 3;
/// A window closed with "back" is gone.
const MSG_LEFT: u32 = WM_APP + 4;

/// Whether the menu is on the screen.
static OPEN: AtomicBool = AtomicBool::new(false);

pub enum Event {
    /// The menu window was just placed and shown, in the middle of the screen when
    /// opened with the `keys`, otherwise at the cursor. With `last` it
    /// starts at the ring used last.
    Opened { last: bool, keys: bool },
    /// A key for the open ring
    Key(Nav),
    /// Shortcut pressed again.
    CloseRequested,
    /// Escape or the "back" shortcut, with the menu open.
    Back,
    /// File selected in the Explorer window the user was in, if any.
    Selection(Vec<PathBuf>),
    /// Another program already owns the shortcut, the one to go back if true.
    ShortcutTaken(bool),
}

/// Round corners, a shadow and a thin border of this color, all by the system. False
/// before Windows 11, which has none of them for windows like ours.
pub fn soften(hwnd: isize, border: egui::Color32) -> bool {
    let hwnd = HWND(hwnd as *mut _);
    let color = u32::from_le_bytes([border.r(), border.g(), border.b(), 0]);
    unsafe {
        let round = &DWMWCP_ROUND as *const _ as *const _;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, round, 4).is_ok()
            && DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR, &color as *const _ as *const _, 4).is_ok()
    }
}

/// Owned by the launcher UI; talks to the listener thread.
pub struct Overlay {
    hwnd: isize,
    thread_id: Arc<AtomicU32>,
    pub events: mpsc::Receiver<Event>,
}

impl Overlay {
    /// Start listening. With `show` the menu opens once right away. With `resident` false
    /// no global shortcut is installed (one-off menu for a given file).
    pub fn start(ctx: egui::Context, hwnd: isize, size: f32, resident: bool, show: bool) -> Self {
        if !show {
            move_away(hwnd);
        }
        // Never take focus, so the program being used keeps it.
        unsafe {
            let h = HWND(hwnd as *mut _);
            let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let extra = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize;
            SetWindowLongPtrW(h, GWL_EXSTYLE, style | extra);
        }
        let (tx, events) = mpsc::channel();
        let thread_id = Arc::new(AtomicU32::new(0));
        let listener = Listener { ctx, hwnd, size, tx };
        let id = thread_id.clone();
        std::thread::spawn(move || {
            id.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
            listener.run(resident, show);
        });
        Self { hwnd, thread_id, events }
    }

    /// Park the window off-screen. Really hiding it would make eframe spin at
    /// 100% CPU: it busy-waits for repaints Windows never sends to hidden windows.
    pub fn hide(&self) {
        unsafe {
            move_away(self.hwnd);
            OPEN.store(false, Ordering::SeqCst);
            let id = self.thread_id.load(Ordering::SeqCst);
            let _ = PostThreadMessageW(id, MSG_HIDDEN, WPARAM(0), LPARAM(0));
        }
    }

    /// Forget clicks made before the menu opened.
    pub fn reset_clicks(&self) {
        unsafe {
            GetAsyncKeyState(VK_LBUTTON.0 as i32);
            GetAsyncKeyState(VK_RBUTTON.0 as i32);
        }
    }

    /// True if a mouse button was pressed outside our window. The menu has no
    /// focus to lose, so this is how it notices clicks elsewhere.
    pub fn pressed_outside(&self) -> bool {
        unsafe {
            // Non-zero also covers a quick tap since the previous call.
            let pressed = |vk: VIRTUAL_KEY| GetAsyncKeyState(vk.0 as i32) != 0;
            if !(pressed(VK_LBUTTON) | pressed(VK_RBUTTON)) {
                return false;
            }
            let (mut p, mut r) = (POINT::default(), Default::default());
            GetCursorPos(&mut p).is_ok()
                && GetWindowRect(HWND(self.hwnd as *mut _), &mut r).is_ok()
                && !((r.left..r.right).contains(&p.x) && (r.top..r.bottom).contains(&p.y))
        }
    }
}

struct Listener {
    ctx: egui::Context,
    hwnd: isize,
    size: f32,
    tx: mpsc::Sender<Event>,
}

impl Listener {
    fn send(&self, event: Event) {
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }

    fn run(self, resident: bool, show: bool) {
        let mut active: Option<Shortcuts> = None;
        let mut hook: Option<HHOOK> = None;
        // What the keys of the open ring do
        let mut ring: Vec<Nav> = vec![];
        unsafe {
            if resident {
                self.install(Shortcuts::load(), &mut active, &mut hook);
                // Picks up changes saved by the settings window.
                SetTimer(None, 0, 1000, None);
            }
            if show {
                ring = self.show(false, false);
            }

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                match (msg.message, msg.wParam.0 as i32) {
                    (WM_HOTKEY, HOTKEY_ESCAPE) => self.send(Event::Back),
                    (WM_HOTKEY, id) if id >= HOTKEY_RING => {
                        if let Some(&key) = ring.get((id - HOTKEY_RING) as usize) {
                            self.send(Event::Key(key));
                        }
                    }
                    (WM_HOTKEY, HOTKEY_BACK) | (MSG_BACK, _) => {
                        if let Some(keys) = self.back(msg.message == WM_HOTKEY) {
                            ring = keys;
                        }
                    }
                    (MSG_LEFT, keys) if !OPEN.load(Ordering::SeqCst) => ring = self.show(true, keys != 0),
                    (WM_HOTKEY, _) | (MSG_TRIGGER, _) => {
                        if OPEN.load(Ordering::SeqCst) {
                            self.send(Event::CloseRequested);
                        } else {
                            ring = self.show(false, msg.message == WM_HOTKEY);
                        }
                    }
                    (MSG_HIDDEN, _) => {
                        let _ = UnregisterHotKey(None, HOTKEY_ESCAPE);
                        for i in 0..std::mem::take(&mut ring).len() {
                            let _ = UnregisterHotKey(None, HOTKEY_RING + i as i32);
                        }
                    }
                    (WM_TIMER, _) => {
                        let wanted = Shortcuts::load();
                        if active != Some(wanted) {
                            self.install(wanted, &mut active, &mut hook);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    unsafe fn install(
        &self,
        wanted: Shortcuts,
        active: &mut Option<Shortcuts>,
        hook: &mut Option<HHOOK>,
    ) {
        let _ = UnregisterHotKey(None, HOTKEY_MENU);
        let _ = UnregisterHotKey(None, HOTKEY_BACK);
        if let Some(h) = hook.take() {
            let _ = UnhookWindowsHookEx(h);
        }
        MOUSE_SHORTCUTS.set([None; 2]);
        *active = Some(wanted);
        let key = wanted.key.is_none_or(|s| register(HOTKEY_MENU, s).is_ok());
        let back = wanted.back_key.is_none_or(|s| register(HOTKEY_BACK, s).is_ok());
        // The hook sees every mouse event, so it only exists when needed.
        if wanted.mouse.or(wanted.back_mouse).is_some() {
            MOUSE_SHORTCUTS.set([wanted.mouse, wanted.back_mouse]);
            *hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0).ok();
        }
        if !key || wanted.mouse.is_some() && hook.is_none() {
            self.send(Event::ShortcutTaken(false));
        } else if !back || wanted.back_mouse.is_some() && hook.is_none() {
            self.send(Event::ShortcutTaken(true));
        }
    }

    /// One ring back. Without the menu: open it at the ring used last, after
    /// closing the window in use if it is one of ours. Returns the keys if it opened.
    unsafe fn back(&self, keys: bool) -> Option<Vec<Nav>> {
        if OPEN.load(Ordering::SeqCst) {
            self.send(Event::Back);
            return None;
        }
        let window = match in_front() {
            Front::Ours(window) => window,
            Front::Other => return Some(self.show(true, keys)),
            Front::Busy => return None,
        };
        if is_dialog(window) {
            let _ = PostMessageW(window, WM_CLOSE, WPARAM(0), LPARAM(0));
        } else {
            // Like the key, so a page looked at closely returns to the others first.
            let key = WPARAM(VK_ESCAPE.0 as usize);
            let _ = PostMessageW(window, WM_KEYDOWN, key, LPARAM(0x0001_0001));
            let _ = PostMessageW(window, WM_KEYUP, key, LPARAM(0xC001_0001));
        }
        // Not here: the mouse stands still while this thread is busy.
        let (window, listener) = (window.0 as isize, GetCurrentThreadId());
        std::thread::spawn(move || {
            for _ in 0..200 {
                if !IsWindow(HWND(window as *mut _)).as_bool() {
                    let _ = PostThreadMessageW(listener, MSG_LEFT, WPARAM(keys as usize), LPARAM(0));
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        None
    }

    /// Center the window on the cursor, kept inside the monitor's work area. With `keys`
    /// in the middle of the monitor being used. Returns what the ring's keys do.
    unsafe fn show(&self, last: bool, keys: bool) -> Vec<Nav> {
        let hwnd = HWND(self.hwnd as *mut _);
        let front = GetForegroundWindow();
        let foreground = front.0 as isize;
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = if keys && !front.is_invalid() {
            MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
        };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let size = (self.size * dpi as f32 / 96.0).round() as i32;
        let area = info.rcWork;
        if keys {
            cursor = POINT { x: (area.left + area.right) / 2, y: (area.top + area.bottom) / 2 };
        }
        let x = (cursor.x - size / 2).min(area.right - size).max(area.left);
        let y = (cursor.y - size / 2).min(area.bottom - size).max(area.top);

        OPEN.store(true, Ordering::SeqCst);
        // Moving to a monitor with another scale makes the window resize
        // itself, so the final size is applied in a second call.
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, size, size, SWP_NOACTIVATE);
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, size, size, flags);
        let _ = RegisterHotKey(None, HOTKEY_ESCAPE, MOD_NOREPEAT, VK_ESCAPE.0 as u32);
        // Only while it is open, and without taking the focus from the program in use.
        let ring = nav::all(&Shortcuts::load().ring);
        for (i, &(vk, shift, nav)) in ring.iter().enumerate() {
            let mut mods = if shift { MOD_SHIFT } else { HOT_KEY_MODIFIERS(0) };
            if !nav.repeats() {
                mods = HOT_KEY_MODIFIERS(mods.0 | MOD_NOREPEAT.0);
            }
            let _ = RegisterHotKey(None, HOTKEY_RING + i as i32, mods, vk as u32);
        }
        self.send(Event::Opened { last, keys });

        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Event::Selection(explorer_selection(foreground)));
            ctx.request_repaint();
        });
        ring.into_iter().map(|k| k.2).collect()
    }
}

unsafe fn is_dialog(window: HWND) -> bool {
    let mut class = [0u16; 16];
    let len = GetClassNameW(window, &mut class) as usize;
    String::from_utf16_lossy(&class[..len]) == "#32770"
}

/// The window in use.
enum Front {
    Other,
    /// One of ours that "back" closes
    Ours(HWND),
    /// One of ours that needs the button itself
    Busy,
}

unsafe fn in_front() -> Front {
    let window = GetForegroundWindow();
    let mut pid = 0;
    GetWindowThreadProcessId(window, Some(&mut pid));
    let ours = std::env::current_exe().unwrap_or_default();
    if !program_of(pid).is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(&ours)) {
        return Front::Other;
    }
    let mut title = [0u16; 64];
    let len = GetWindowTextW(window, &mut title) as usize;
    // "Save as" and the like belong to a window: there the button is for the folders.
    let owned = GetWindow(window, GW_OWNER).is_ok_and(|w| !w.is_invalid());
    if owned || String::from_utf16_lossy(&title[..len]) == settings::RECORDING {
        return Front::Busy;
    }
    Front::Ours(window)
}

unsafe fn program_of(pid: u32) -> Option<PathBuf> {
    let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let (mut path, mut len) = ([0u16; 1024], 1024);
    let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut len);
    let _ = CloseHandle(process);
    result.ok()?;
    Some(PathBuf::from(String::from_utf16_lossy(&path[..len as usize])))
}

unsafe fn register(id: i32, s: Shortcut) -> windows::core::Result<()> {
    let Button::Key(vk) = s.button else { return Ok(()) };
    let mut mods = MOD_NOREPEAT;
    for (on, m) in [(s.ctrl, MOD_CONTROL), (s.alt, MOD_ALT), (s.shift, MOD_SHIFT), (s.win, MOD_WIN)] {
        if on {
            mods = HOT_KEY_MODIFIERS(mods.0 | m.0);
        }
    }
    RegisterHotKey(None, id, mods, vk as u32)
}

/// Whether the shortcut could be registered now, i.e. nobody else owns it.
pub fn is_available(s: Shortcut) -> bool {
    const PROBE: i32 = 3;
    unsafe {
        let ok = register(PROBE, s).is_ok();
        let _ = UnregisterHotKey(None, PROBE);
        ok
    }
}

thread_local! {
    // Low-level hooks run on the thread that installed them.
    /// Opening the menu and going back
    static MOUSE_SHORTCUTS: Cell<[Option<Shortcut>; 2]> = const { Cell::new([None; 2]) };
    static SWALLOW_UP: Cell<Option<Button>> = const { Cell::new(None) };
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let msg = wparam.0 as u32;
    if code >= 0 && matches!(msg, WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP) {
        let data = (*(lparam.0 as *const MSLLHOOKSTRUCT)).mouseData >> 16;
        let button = match (msg, data) {
            (WM_MBUTTONDOWN | WM_MBUTTONUP, _) => Button::Middle,
            (_, 1) => Button::Mouse4,
            _ => Button::Mouse5,
        };
        if matches!(msg, WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
            let [open, back] = MOUSE_SHORTCUTS.get();
            let pressed = |s: Option<Shortcut>| s.is_some_and(|s| s.button == button && modifiers_match(s));
            let message = if pressed(open) {
                Some(MSG_TRIGGER)
            } else if pressed(back) && !matches!(in_front(), Front::Busy) {
                Some(MSG_BACK)
            } else {
                None
            };
            if let Some(message) = message {
                SWALLOW_UP.set(Some(button));
                let _ = PostThreadMessageW(GetCurrentThreadId(), message, WPARAM(0), LPARAM(0));
                return LRESULT(1);
            }
        } else if SWALLOW_UP.get() == Some(button) {
            // The program below never saw the press, so hide the release.
            SWALLOW_UP.set(None);
            return LRESULT(1);
        }
    }
    CallNextHookEx(None, code, wparam, lparam)
}

unsafe fn modifiers_match(s: Shortcut) -> bool {
    let down = |vk: VIRTUAL_KEY| GetAsyncKeyState(vk.0 as i32) < 0;
    down(VK_CONTROL) == s.ctrl
        && down(VK_MENU) == s.alt
        && down(VK_SHIFT) == s.shift
        && (down(VK_LWIN) || down(VK_RWIN)) == s.win
}

/// True for the first resident launcher; later ones should not start.
pub fn claim_single_instance() -> bool {
    unsafe {
        // The handle is deliberately leaked: it lives as long as the process.
        let handle = CreateMutexW(None, false, w!("Local\\FaresLauncher"));
        handle.is_ok() && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Park a window where nobody sees it.
pub fn move_away(hwnd: isize) {
    unsafe {
        let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER;
        let _ = SetWindowPos(HWND(hwnd as *mut _), None, OFFSCREEN, OFFSCREEN, 0, 0, flags);
    }
}

/// Make the window cover `area` (x, y, width, height) exactly.
pub fn cover(hwnd: isize, area: [i32; 4]) {
    unsafe {
        let hwnd = HWND(hwnd as *mut _);
        let mut r = Default::default();
        let [x, y, w, h] = area;
        if GetWindowRect(hwnd, &mut r).is_ok() && [r.left, r.top, r.right, r.bottom] != [x, y, x + w, y + h] {
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
        }
    }
}

/// A picture of all monitors.
pub struct Capture {
    /// x, y, width and height in screen pixels. x and y can be negative.
    pub area: [i32; 4],
    rgba: Vec<u8>,
}

impl Capture {
    #[cfg(test)]
    pub fn plain(area: [i32; 4], [r, g, b]: [u8; 3]) -> Self {
        Self { area, rgba: [r, g, b, 255].repeat((area[2] * area[3]) as usize) }
    }

    pub fn size(&self) -> [usize; 2] {
        [self.area[2] as usize, self.area[3] as usize]
    }

    /// Red, green and blue. None outside of the picture.
    pub fn color(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        let [w, h] = [self.area[2], self.area[3]];
        let inside = (0..w).contains(&x) && (0..h).contains(&y);
        let at = inside.then(|| (y as usize * w as usize + x as usize) * 4)?;
        self.rgba[at..at + 3].try_into().ok()
    }

    /// Pixels of x, y, width, height, which must be inside the picture.
    pub fn cut(&self, [x, y, w, h]: [usize; 4]) -> Vec<u8> {
        let row = self.size()[0];
        (y..y + h).flat_map(|y| &self.rgba[(y * row + x) * 4..][..w * 4]).copied().collect()
    }
}

pub fn capture_screens() -> Option<Capture> {
    unsafe {
        // Real pixels on every monitor, whatever its scale.
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Let the menu that started us disappear from the screen.
        let _ = DwmFlush();
        let _ = DwmFlush();
        let area = [SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN]
            .map(|m| GetSystemMetrics(m));
        let [x, y, w, h] = area;
        if w <= 0 || h <= 0 {
            return None;
        }
        let screen = GetDC(None);
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, w, h);
        let before = SelectObject(memory, bitmap);
        let copied = BitBlt(memory, 0, 0, w, h, screen, x, y, SRCCOPY | CAPTUREBLT).is_ok();
        SelectObject(memory, before);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top row first
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut rgba = vec![0u8; w as usize * h as usize * 4];
        let to = Some(rgba.as_mut_ptr().cast());
        let rows = GetDIBits(memory, bitmap, 0, h as u32, to, &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(memory);
        ReleaseDC(None, screen);
        if !copied || rows != h {
            return None;
        }
        for p in rgba.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        Some(Capture { area, rgba })
    }
}

/// The middle of the monitor with the window in use.
pub fn middle() -> Option<[i32; 2]> {
    unsafe {
        let mut r = Default::default();
        GetWindowRect(GetForegroundWindow(), &mut r).ok()?;
        let [l, t, r, b] = monitor_at([(r.left + r.right) / 2, (r.top + r.bottom) / 2])?;
        Some([(l + r) / 2, (t + b) / 2])
    }
}

pub fn cursor() -> Option<[i32; 2]> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some([p.x, p.y])
}

/// Left, top, right, bottom of the monitor at a place on the screen.
pub fn monitor_at([x, y]: [i32; 2]) -> Option<[i32; 4]> {
    unsafe {
        let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let r = GetMonitorInfoW(monitor, &mut info).as_bool().then_some(info.rcMonitor)?;
        Some([r.left, r.top, r.right, r.bottom])
    }
}

/// The user's Pictures\\Screenshots folder, where Windows puts its own.
pub fn screenshots_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Screenshots)
}

pub fn documents_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Documents)
}

fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    unsafe {
        let path = SHGetKnownFolderPath(id, KF_FLAG_CREATE, None).ok()?;
        let text = path.to_string().ok();
        CoTaskMemFree(Some(path.0 as *const _));
        text.map(PathBuf::from)
    }
}

/// Local time for file names.
pub fn timestamp() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{}-{:02}-{:02}_{:02}-{:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

/// Let a process we start bring its window to the front.
pub fn allow_foreground(pid: u32) {
    unsafe {
        let _ = AllowSetForegroundWindow(pid);
    }
}

/// The same for whatever program opens next, such as the terminal.
pub fn allow_foreground_any() {
    allow_foreground(ASFW_ANY);
}

/// Files selected in the given Explorer window (or the desktop).
fn explorer_selection(foreground: isize) -> Vec<PathBuf> {
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return vec![];
        }
        let files = selection_in(HWND(foreground as *mut _));
        CoUninitialize();
        files.unwrap_or_default()
    }
}

unsafe fn selection_in(foreground: HWND) -> Option<Vec<PathBuf>> {
    let mut class = [0u16; 64];
    let len = GetClassNameW(foreground, &mut class) as usize;
    let class = String::from_utf16_lossy(&class[..len]);
    let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
    match class.as_str() {
        "CabinetWClass" => {
            // Every Windows 11 tab is listed; the active one is the first child.
            let tab = FindWindowExW(foreground, None, w!("ShellTabWindowClass"), None).ok();
            (0..windows.Count().ok()?).find_map(|i| {
                let browser = browser_of(&windows.Item(&VARIANT::from(i)).ok()?)?;
                let hwnd = browser.GetWindow().ok()?;
                let active = tab.map_or(true, |t| t == hwnd);
                if active && GetAncestor(hwnd, GA_ROOT) == foreground {
                    selected_files(&browser)
                } else {
                    None
                }
            })
        }
        "Progman" | "WorkerW" => {
            let (empty, mut hwnd) = (VARIANT::default(), 0);
            let desktop = windows
                .FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd, SWFO_NEEDDISPATCH)
                .ok()?;
            selected_files(&browser_of(&desktop)?)
        }
        _ => None,
    }
}

unsafe fn browser_of(window: &IDispatch) -> Option<IShellBrowser> {
    let provider: IServiceProvider = window.cast().ok()?;
    provider.QueryService(&SID_STopLevelBrowser).ok()
}

unsafe fn selected_files(browser: &IShellBrowser) -> Option<Vec<PathBuf>> {
    let view: IFolderView2 = browser.QueryActiveShellView().ok()?.cast().ok()?;
    let items = view.GetSelection(false).ok()?;
    // More would not fit on the command line of the editor.
    let file = |i| {
        let name = items.GetItemAt(i).ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0 as *const _));
        path.map(PathBuf::from).filter(|p| p.is_file())
    };
    Some((0..items.GetCount().ok()?.min(100)).filter_map(file).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Takes the keys of the ring for an instant, so nothing else may be using them.
    #[test]
    #[ignore]
    fn the_keys_of_the_ring_are_free() {
        for (i, (vk, shift, nav)) in nav::all(&[None; 6]).into_iter().enumerate() {
            let mods = if shift { MOD_SHIFT } else { HOT_KEY_MODIFIERS(0) };
            unsafe {
                RegisterHotKey(None, 500 + i as i32, mods, vk as u32).unwrap_or_else(|e| panic!("{nav:?}: {e}"));
                UnregisterHotKey(None, 500 + i as i32).unwrap();
            }
        }
    }

    /// Needs an Explorer window with a file selected:
    /// `explorer /select,FILE`, then set FARES_TEST_SELECTED=FILE.
    #[test]
    #[ignore]
    fn reads_explorer_selection() {
        let expected = PathBuf::from(std::env::var_os("FARES_TEST_SELECTED").unwrap());
        let mut found = false;
        let mut after = HWND::default();
        while let Ok(h) = unsafe { FindWindowExW(None, after, w!("CabinetWClass"), None) } {
            found |= explorer_selection(h.0 as isize).contains(&expected);
            after = h;
        }
        assert!(found);
    }
}
