//! Windows integration: the global shortcut, placing the menu window at the
//! cursor, and reading the file selected in Explorer.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc};

use eframe::egui;
use windows::core::{w, Interface, VARIANT};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IDispatch, IServiceProvider,
    CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentThreadId};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, VIRTUAL_KEY, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_LWIN,
    VK_MENU, VK_RBUTTON, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::{
    IFolderView2, IShellBrowser, IShellWindows, SID_STopLevelBrowser, ShellWindows,
    SIGDN_FILESYSPATH, SWC_DESKTOP, SWFO_NEEDDISPATCH,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::shortcut::{Button, Shortcut};

const HOTKEY_MENU: i32 = 1;
const HOTKEY_ESCAPE: i32 = 2;
/// Beyond any monitor layout.
const OFFSCREEN: i32 = -30000;
/// Thread messages, sent only to our own listener thread.
const MSG_TRIGGER: u32 = WM_APP + 1;
const MSG_HIDDEN: u32 = WM_APP + 2;

pub enum Event {
    /// The menu window was just placed at the cursor and shown.
    Opened,
    /// Shortcut pressed again, or Escape.
    CloseRequested,
    /// File selected in the Explorer window the user was in, if any.
    Selection(Option<PathBuf>),
    /// Another program already owns the shortcut.
    ShortcutTaken,
}

/// Owned by the launcher UI; talks to the listener thread.
pub struct Overlay {
    hwnd: isize,
    open: Arc<AtomicBool>,
    thread_id: Arc<AtomicU32>,
    pub events: mpsc::Receiver<Event>,
}

impl Overlay {
    /// Start listening. The menu opens once right away. With `resident` false
    /// no global shortcut is installed (one-off menu for a given file).
    pub fn start(ctx: egui::Context, hwnd: isize, size: f32, resident: bool) -> Self {
        // Never take focus, so the program being used keeps it.
        unsafe {
            let h = HWND(hwnd as *mut _);
            let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
            let extra = (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW).0 as isize;
            SetWindowLongPtrW(h, GWL_EXSTYLE, style | extra);
        }
        let (tx, events) = mpsc::channel();
        let open = Arc::new(AtomicBool::new(false));
        let thread_id = Arc::new(AtomicU32::new(0));
        let listener = Listener { ctx, hwnd, size, open: open.clone(), tx };
        let id = thread_id.clone();
        std::thread::spawn(move || {
            id.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);
            listener.run(resident);
        });
        Self { hwnd, open, thread_id, events }
    }

    /// Park the window off-screen. Really hiding it would make eframe spin at
    /// 100% CPU: it busy-waits for repaints Windows never sends to hidden windows.
    pub fn hide(&self) {
        unsafe {
            let hwnd = HWND(self.hwnd as *mut _);
            let flags = SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER;
            let _ = SetWindowPos(hwnd, None, OFFSCREEN, OFFSCREEN, 0, 0, flags);
            self.open.store(false, Ordering::SeqCst);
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
    open: Arc<AtomicBool>,
    tx: mpsc::Sender<Event>,
}

impl Listener {
    fn send(&self, event: Event) {
        let _ = self.tx.send(event);
        self.ctx.request_repaint();
    }

    fn run(self, resident: bool) {
        let mut active: Option<Shortcut> = None;
        let mut hook: Option<HHOOK> = None;
        unsafe {
            if resident {
                self.install(Shortcut::load(), &mut active, &mut hook);
                // Picks up changes saved by the settings window.
                SetTimer(None, 0, 1000, None);
            }
            self.show();

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                match (msg.message, msg.wParam.0 as i32) {
                    (WM_HOTKEY, HOTKEY_ESCAPE) => self.send(Event::CloseRequested),
                    (WM_HOTKEY, _) | (MSG_TRIGGER, _) => {
                        if self.open.load(Ordering::SeqCst) {
                            self.send(Event::CloseRequested);
                        } else {
                            self.show();
                        }
                    }
                    (MSG_HIDDEN, _) => {
                        let _ = UnregisterHotKey(None, HOTKEY_ESCAPE);
                    }
                    (WM_TIMER, _) => {
                        let wanted = Shortcut::load();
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
        shortcut: Shortcut,
        active: &mut Option<Shortcut>,
        hook: &mut Option<HHOOK>,
    ) {
        let _ = UnregisterHotKey(None, HOTKEY_MENU);
        if let Some(h) = hook.take() {
            let _ = UnhookWindowsHookEx(h);
        }
        MOUSE_SHORTCUT.set(None);
        *active = Some(shortcut);
        // The hook sees every mouse event, so it only exists when needed.
        let ok = if shortcut.is_mouse() {
            MOUSE_SHORTCUT.set(Some(shortcut));
            *hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), None, 0).ok();
            hook.is_some()
        } else {
            register(HOTKEY_MENU, shortcut).is_ok()
        };
        if !ok {
            self.send(Event::ShortcutTaken);
        }
    }

    /// Center the window on the cursor, kept inside the monitor's work area.
    unsafe fn show(&self) {
        let hwnd = HWND(self.hwnd as *mut _);
        let foreground = GetForegroundWindow().0 as isize;
        let mut cursor = POINT::default();
        let _ = GetCursorPos(&mut cursor);
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = GetMonitorInfoW(monitor, &mut info);
        let (mut dpi, mut dpi_y) = (96, 96);
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let size = (self.size * dpi as f32 / 96.0).round() as i32;
        let area = info.rcWork;
        let x = (cursor.x - size / 2).min(area.right - size).max(area.left);
        let y = (cursor.y - size / 2).min(area.bottom - size).max(area.top);

        self.open.store(true, Ordering::SeqCst);
        // Moving to a monitor with another scale makes the window resize
        // itself, so the final size is applied in a second call.
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, size, size, SWP_NOACTIVATE);
        let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, x, y, size, size, flags);
        let _ = RegisterHotKey(None, HOTKEY_ESCAPE, MOD_NOREPEAT, VK_ESCAPE.0 as u32);
        self.send(Event::Opened);

        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(Event::Selection(explorer_selection(foreground)));
            ctx.request_repaint();
        });
    }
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
    static MOUSE_SHORTCUT: Cell<Option<Shortcut>> = const { Cell::new(None) };
    static SWALLOW_UP: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let msg = wparam.0 as u32;
    if code >= 0 && matches!(msg, WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP) {
        if let Some(s) = MOUSE_SHORTCUT.get() {
            let data = (*(lparam.0 as *const MSLLHOOKSTRUCT)).mouseData >> 16;
            let button = match (msg, data) {
                (WM_MBUTTONDOWN | WM_MBUTTONUP, _) => Button::Middle,
                (_, 1) => Button::Mouse4,
                _ => Button::Mouse5,
            };
            if button == s.button {
                let is_down = matches!(msg, WM_MBUTTONDOWN | WM_XBUTTONDOWN);
                if is_down && modifiers_match(s) {
                    SWALLOW_UP.set(true);
                    let _ = PostThreadMessageW(GetCurrentThreadId(), MSG_TRIGGER, WPARAM(0), LPARAM(0));
                    return LRESULT(1);
                }
                // The program below never saw the press, so hide the release.
                if !is_down && SWALLOW_UP.replace(false) {
                    return LRESULT(1);
                }
            }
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

/// Let a process we start bring its window to the front.
pub fn allow_foreground(pid: u32) {
    unsafe {
        let _ = AllowSetForegroundWindow(pid);
    }
}

/// First file selected in the given Explorer window (or the desktop).
fn explorer_selection(foreground: isize) -> Option<PathBuf> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let path = selection_in(HWND(foreground as *mut _));
        CoUninitialize();
        path
    }
}

unsafe fn selection_in(foreground: HWND) -> Option<PathBuf> {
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
                    selected_file(&browser)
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
            selected_file(&browser_of(&desktop)?)
        }
        _ => None,
    }
}

unsafe fn browser_of(window: &IDispatch) -> Option<IShellBrowser> {
    let provider: IServiceProvider = window.cast().ok()?;
    provider.QueryService(&SID_STopLevelBrowser).ok()
}

unsafe fn selected_file(browser: &IShellBrowser) -> Option<PathBuf> {
    let view: IFolderView2 = browser.QueryActiveShellView().ok()?.cast().ok()?;
    let item = view.GetSelection(false).ok()?.GetItemAt(0).ok()?;
    let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let path = name.to_string().ok();
    CoTaskMemFree(Some(name.0 as *const _));
    path.map(PathBuf::from).filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs an Explorer window with a file selected:
    /// `explorer /select,FILE`, then set FARES_TEST_SELECTED=FILE.
    #[test]
    #[ignore]
    fn reads_explorer_selection() {
        let expected = PathBuf::from(std::env::var_os("FARES_TEST_SELECTED").unwrap());
        let mut found = false;
        let mut after = HWND::default();
        while let Ok(h) = unsafe { FindWindowExW(None, after, w!("CabinetWClass"), None) } {
            found |= explorer_selection(h.0 as isize).as_ref() == Some(&expected);
            after = h;
        }
        assert!(found);
    }
}
