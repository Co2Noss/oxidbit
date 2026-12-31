//! Notification-area (system tray) icon.
//!
//! * Windows: a hidden top-level window owns a `Shell_NotifyIconW` icon on its
//!   own message-loop thread.
//! * Linux: a StatusNotifierItem (`org.kde.StatusNotifierItem`) plus a
//!   `com.canonical.dbusmenu` menu on the session bus through zbus.
//! * macOS: an `NSStatusItem` with an `NSMenu` in AppKit.
//!
//! The tray menu has a one-line status item, Show, Pause all, Resume all, Open
//! download folder and Exit. Other targets return an `Unsupported` error so the
//! caller keeps its normal minimize and close behavior.

use crate::PlatformError;

/// Labels and callbacks for the tray icon.
pub struct TrayOptions {
    /// Hover tooltip text. It is cut to 127 UTF-16 units on Windows.
    pub tooltip: String,
    /// One-line status shown above the menu actions.
    pub status: String,
    /// Menu item that brings the main window back.
    pub show_label: String,
    /// Menu item that pauses every torrent.
    pub pause_label: String,
    /// Menu item that resumes every torrent.
    pub resume_label: String,
    /// Menu item that opens the download folder.
    pub open_downloads_label: String,
    /// Menu item that exits OxidBit.
    pub exit_label: String,
    /// Called on left-click, double-click, activation, or the Show menu item.
    pub on_show: Box<dyn Fn() + Send + Sync>,
    /// Called from the Pause all menu item.
    pub on_pause_all: Box<dyn Fn() + Send + Sync>,
    /// Called from the Resume all menu item.
    pub on_resume_all: Box<dyn Fn() + Send + Sync>,
    /// Called from the Open download folder menu item.
    pub on_open_downloads: Box<dyn Fn() + Send + Sync>,
    /// Called from the Exit menu item.
    pub on_exit: Box<dyn Fn() + Send + Sync>,
}

#[cfg(target_os = "linux")]
#[path = "tray_linux.rs"]
mod tray_linux;

#[cfg(target_os = "macos")]
#[path = "tray_macos.rs"]
mod tray_macos;

/// Handle for the tray icon. Dropping it removes the icon and stops its thread.
#[cfg(windows)]
pub struct TrayIcon {
    inner: win::Inner,
}

#[cfg(windows)]
impl TrayIcon {
    /// Add the tray icon. Returns an error when the icon cannot be created, so
    /// the app can fall back to a normal taskbar window.
    pub fn spawn(options: TrayOptions) -> Result<Self, PlatformError> {
        Ok(Self {
            inner: win::Inner::spawn(options)?,
        })
    }

    /// Replace the hover tooltip.
    pub fn set_tooltip(&self, tooltip: &str) {
        self.inner.set_tooltip(tooltip);
    }

    /// Replace the one-line status shown at the top of the menu.
    pub fn set_status(&self, status: &str) {
        self.inner.set_status(status);
    }

    /// Show a notification balloon. Returns true when Windows accepted it.
    pub fn notify(&self, title: &str, body: &str) -> bool {
        self.inner.notify(title, body)
    }

    /// Show or hide the tray icon.
    pub fn set_visible(&self, visible: bool) {
        self.inner.set_visible(visible);
    }
}

/// Handle for the tray icon. Dropping it removes the icon and stops its thread.
#[cfg(target_os = "linux")]
pub struct TrayIcon {
    inner: tray_linux::Inner,
}

#[cfg(target_os = "linux")]
impl TrayIcon {
    /// Register a StatusNotifierItem on the session bus.
    pub fn spawn(options: TrayOptions) -> Result<Self, PlatformError> {
        Ok(Self {
            inner: tray_linux::Inner::spawn(options)?,
        })
    }

    /// Replace the hover tooltip.
    pub fn set_tooltip(&self, tooltip: &str) {
        self.inner.set_tooltip(tooltip);
    }

    /// Replace the one-line status shown at the top of the menu.
    pub fn set_status(&self, status: &str) {
        self.inner.set_status(status);
    }

    /// Show a desktop notification (best effort). Returns true when queued to
    /// the live tray thread and false when the tray thread is gone.
    pub fn notify(&self, title: &str, body: &str) -> bool {
        self.inner.notify(title, body)
    }

    /// Show or hide the tray icon.
    pub fn set_visible(&self, visible: bool) {
        self.inner.set_visible(visible);
    }
}

/// Handle for the tray icon. Dropping it removes the icon.
#[cfg(target_os = "macos")]
pub struct TrayIcon {
    inner: tray_macos::Inner,
}

#[cfg(target_os = "macos")]
impl TrayIcon {
    /// Add an `NSStatusItem` to the macOS menu bar.
    pub fn spawn(options: TrayOptions) -> Result<Self, PlatformError> {
        Ok(Self {
            inner: tray_macos::Inner::spawn(options)?,
        })
    }

    /// Replace the hover tooltip.
    pub fn set_tooltip(&self, tooltip: &str) {
        self.inner.set_tooltip(tooltip);
    }

    /// Replace the one-line status shown at the top of the menu.
    pub fn set_status(&self, status: &str) {
        self.inner.set_status(status);
    }

    /// Show a notification (best effort through NSUserNotification). Returns
    /// true when queued to the main queue.
    pub fn notify(&self, title: &str, body: &str) -> bool {
        self.inner.notify(title, body)
    }

    /// Show or hide the menu-bar item.
    pub fn set_visible(&self, visible: bool) {
        self.inner.set_visible(visible);
    }
}

/// Tray icons are not available on this platform.
#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub struct TrayIcon;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl TrayIcon {
    /// Always returns an `Unsupported` error on platforms without a tray.
    pub fn spawn(_options: TrayOptions) -> Result<Self, PlatformError> {
        Err(PlatformError::Unsupported(
            "the notification-area tray icon is not available on this platform".to_string(),
        ))
    }

    /// No-op when no tray icon exists.
    pub fn set_tooltip(&self, _tooltip: &str) {}

    /// No-op when no tray icon exists.
    pub fn set_status(&self, _status: &str) {}

    /// No-op when no tray icon exists; always returns false.
    pub fn notify(&self, _title: &str, _body: &str) -> bool {
        false
    }

    /// No-op when no tray icon exists.
    pub fn set_visible(&self, _visible: bool) {}
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::thread::{self, JoinHandle};

    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Shell::{
        ExtractIconExW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE,
        NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
        DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, HCURSOR, HICON, IDC_ARROW,
        IDI_APPLICATION, LoadCursorW, LoadIconW, MF_DISABLED, MF_GRAYED, MF_SEPARATOR, MF_STRING,
        MSG, PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW,
        SetForegroundWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage,
        WNDCLASSEXW, WM_APP, WM_CANCELMODE, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK,
        WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP,
    };

    const TRAY_CALLBACK_MESSAGE: u32 = WM_APP + 1;
    const TRAY_ICON_ID: u32 = 1;
    const MENU_SHOW: u32 = 1;
    const MENU_PAUSE_ALL: u32 = 2;
    const MENU_RESUME_ALL: u32 = 3;
    const MENU_OPEN_DOWNLOADS: u32 = 4;
    const MENU_EXIT: u32 = 5;
    /// `NIN_SELECT` is `WM_USER`; the keyboard select notification is the next value.
    const NIN_SELECT: u32 = 1024;
    const NIN_KEYSELECT: u32 = 1025;
    const TRAY_CLASS: &str = "OxidBitTrayWindow";
    const TRAY_TITLE: &str = "OxidBit Tray";
    const TASKBAR_CREATED: &str = "TaskbarCreated";

    /// State shared with the window procedure. Handles are stored as `isize`
    /// so the value can live in a global `Mutex`.
    struct TrayState {
        on_show: Arc<dyn Fn() + Send + Sync>,
        on_pause_all: Arc<dyn Fn() + Send + Sync>,
        on_resume_all: Arc<dyn Fn() + Send + Sync>,
        on_open_downloads: Arc<dyn Fn() + Send + Sync>,
        on_exit: Arc<dyn Fn() + Send + Sync>,
        /// NUL-terminated status line; empty when there is no status text.
        status: Vec<u16>,
        show_label: Vec<u16>,
        pause_label: Vec<u16>,
        resume_label: Vec<u16>,
        open_downloads_label: Vec<u16>,
        exit_label: Vec<u16>,
        taskbar_created: u32,
        hwnd: isize,
        icon: isize,
        tooltip: [u16; 128],
        visible: bool,
    }

    impl TrayState {
        fn notify_data(&self) -> NOTIFYICONDATAW {
            // SAFETY: NOTIFYICONDATAW is a plain C struct; zero is a valid start.
            let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = self.hwnd as HWND;
            nid.uID = TRAY_ICON_ID;
            nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            nid.uCallbackMessage = TRAY_CALLBACK_MESSAGE;
            nid.hIcon = self.icon as HICON;
            nid.szTip = self.tooltip;
            nid
        }
    }

    /// Copy of the menu data cloned out of the global mutex before callbacks
    /// run, so a callback may safely call back into the tray API.
    struct MenuSnapshot {
        on_show: Arc<dyn Fn() + Send + Sync>,
        on_pause_all: Arc<dyn Fn() + Send + Sync>,
        on_resume_all: Arc<dyn Fn() + Send + Sync>,
        on_open_downloads: Arc<dyn Fn() + Send + Sync>,
        on_exit: Arc<dyn Fn() + Send + Sync>,
        status: Vec<u16>,
        show_label: Vec<u16>,
        pause_label: Vec<u16>,
        resume_label: Vec<u16>,
        open_downloads_label: Vec<u16>,
        exit_label: Vec<u16>,
    }

    static TRAY_STATE: Mutex<Option<TrayState>> = Mutex::new(None);

    pub(super) struct Inner {
        hwnd: isize,
        thread: Option<JoinHandle<()>>,
    }

    impl Inner {
        pub(super) fn spawn(options: TrayOptions) -> Result<Self, PlatformError> {
            let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<isize, String>>(1);
            let thread = thread::Builder::new()
                .name("oxidbit-tray".to_string())
                .spawn(move || run_tray(options, ready_tx))
                .map_err(|err| {
                    PlatformError::Unsupported(format!(
                        "could not start the tray icon thread: {err}"
                    ))
                })?;
            match ready_rx.recv() {
                Ok(Ok(hwnd)) => Ok(Self {
                    hwnd,
                    thread: Some(thread),
                }),
                Ok(Err(err)) => {
                    let _ = thread.join();
                    Err(PlatformError::Unsupported(err))
                }
                Err(_) => {
                    let _ = thread.join();
                    Err(PlatformError::Unsupported(
                        "the tray icon thread stopped before it was ready".to_string(),
                    ))
                }
            }
        }

        fn with_state<R>(&self, f: impl FnOnce(&mut TrayState) -> R) -> Option<R> {
            let mut guard = TRAY_STATE.lock().ok()?;
            let state = guard.as_mut()?;
            if state.hwnd != self.hwnd {
                return None;
            }
            Some(f(state))
        }

        pub(super) fn set_tooltip(&self, tooltip: &str) {
            let update = self.with_state(|state| {
                fill_utf16(&mut state.tooltip, tooltip);
                if state.visible {
                    Some(state.notify_data())
                } else {
                    None
                }
            });
            if let Some(Some(nid)) = update {
                // SAFETY: `nid` describes this window's icon and is valid for the call.
                unsafe {
                    Shell_NotifyIconW(NIM_MODIFY, &nid);
                }
            }
        }

        pub(super) fn set_status(&self, status: &str) {
            self.with_state(|state| {
                state.status = if status.is_empty() {
                    Vec::new()
                } else {
                    wide_null(status)
                };
            });
        }

        pub(super) fn notify(&self, title: &str, body: &str) -> bool {
            let nid = self.with_state(|state| {
                if !state.visible {
                    return None;
                }
                let mut nid = state.notify_data();
                nid.uFlags = NIF_INFO;
                fill_utf16(&mut nid.szInfoTitle, title);
                fill_utf16(&mut nid.szInfo, body);
                nid.dwInfoFlags = NIIF_INFO;
                Some(nid)
            });
            match nid {
                Some(Some(nid)) => {
                    // SAFETY: `nid` describes this window's icon and is valid for the call.
                    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) != 0 }
                }
                _ => false,
            }
        }

        pub(super) fn set_visible(&self, visible: bool) {
            let nid = self.with_state(|state| {
                if state.visible == visible {
                    return None;
                }
                state.visible = visible;
                Some(state.notify_data())
            });
            let Some(Some(nid)) = nid else {
                return;
            };
            // SAFETY: `nid` describes this window's icon and is valid for the call.
            unsafe {
                if visible {
                    Shell_NotifyIconW(NIM_ADD, &nid);
                } else {
                    Shell_NotifyIconW(NIM_DELETE, &nid);
                }
            }
        }
    }

    impl Drop for Inner {
        fn drop(&mut self) {
            if self.hwnd != 0 {
                // SAFETY: the handle belongs to the tray thread and stays valid
                // until that thread handles WM_CLOSE. WM_CANCELMODE closes an
                // open popup menu first so TrackPopupMenu cannot block the join.
                unsafe {
                    PostMessageW(self.hwnd as HWND, WM_CANCELMODE, 0, 0);
                    PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0);
                }
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    /// Copy `text` into a fixed NUL-terminated UTF-16 buffer.
    fn fill_utf16(buffer: &mut [u16], text: &str) {
        buffer.fill(0);
        let max = buffer.len().saturating_sub(1);
        for (slot, unit) in buffer.iter_mut().take(max).zip(text.encode_utf16()) {
            *slot = unit;
        }
    }

    fn wide_null(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Use the executable's embedded icon for the tray; fall back to the
    /// generic Windows application icon when no icon resource is present.
    unsafe fn load_icon() -> (HICON, bool) {
        if let Ok(exe) = std::env::current_exe() {
            let path: Vec<u16> = exe
                .as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let mut large: HICON = null_mut();
            let mut small: HICON = null_mut();
            // SAFETY: `path` is a valid NUL-terminated path and both out
            // pointers are valid for the call.
            let count = unsafe { ExtractIconExW(path.as_ptr(), 0, &mut large, &mut small, 1) };
            if count > 0 && !small.is_null() {
                if !large.is_null() {
                    // SAFETY: `large` was returned by ExtractIconExW.
                    unsafe {
                        DestroyIcon(large);
                    }
                }
                return (small, true);
            }
        }
        // SAFETY: IDI_APPLICATION is a shared system icon; do not destroy it.
        let fallback = unsafe { LoadIconW(null_mut(), IDI_APPLICATION) };
        (fallback, false)
    }

    fn show_context_menu(hwnd: HWND, menu: &MenuSnapshot) {
        // SAFETY: all handles come from Win32 calls in this function and the
        // label buffers are NUL-terminated.
        unsafe {
            let popup = CreatePopupMenu();
            if popup.is_null() {
                return;
            }
            if !menu.status.is_empty() {
                AppendMenuW(
                    popup,
                    MF_STRING | MF_DISABLED | MF_GRAYED,
                    0,
                    menu.status.as_ptr(),
                );
                AppendMenuW(popup, MF_SEPARATOR, 0, null());
            }
            AppendMenuW(popup, MF_STRING, MENU_SHOW as usize, menu.show_label.as_ptr());
            AppendMenuW(
                popup,
                MF_STRING,
                MENU_PAUSE_ALL as usize,
                menu.pause_label.as_ptr(),
            );
            AppendMenuW(
                popup,
                MF_STRING,
                MENU_RESUME_ALL as usize,
                menu.resume_label.as_ptr(),
            );
            AppendMenuW(
                popup,
                MF_STRING,
                MENU_OPEN_DOWNLOADS as usize,
                menu.open_downloads_label.as_ptr(),
            );
            AppendMenuW(popup, MF_SEPARATOR, 0, null());
            AppendMenuW(popup, MF_STRING, MENU_EXIT as usize, menu.exit_label.as_ptr());
            let mut point = POINT { x: 0, y: 0 };
            GetCursorPos(&mut point);
            // The foreground window must own the menu so it closes when the
            // user clicks elsewhere, then a null message clears the menu state.
            SetForegroundWindow(hwnd);
            let command = TrackPopupMenu(
                popup,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                hwnd,
                null(),
            );
            PostMessageW(hwnd, WM_NULL, 0, 0);
            DestroyMenu(popup);
            match command as u32 {
                MENU_SHOW => (menu.on_show)(),
                MENU_PAUSE_ALL => (menu.on_pause_all)(),
                MENU_RESUME_ALL => (menu.on_resume_all)(),
                MENU_OPEN_DOWNLOADS => (menu.on_open_downloads)(),
                MENU_EXIT => (menu.on_exit)(),
                _ => {}
            }
        }
    }

    unsafe extern "system" fn tray_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let snapshot = TRAY_STATE.lock().ok().and_then(|guard| {
            guard.as_ref().map(|state| {
                (
                    MenuSnapshot {
                        on_show: Arc::clone(&state.on_show),
                        on_pause_all: Arc::clone(&state.on_pause_all),
                        on_resume_all: Arc::clone(&state.on_resume_all),
                        on_open_downloads: Arc::clone(&state.on_open_downloads),
                        on_exit: Arc::clone(&state.on_exit),
                        status: state.status.clone(),
                        show_label: state.show_label.clone(),
                        pause_label: state.pause_label.clone(),
                        resume_label: state.resume_label.clone(),
                        open_downloads_label: state.open_downloads_label.clone(),
                        exit_label: state.exit_label.clone(),
                    },
                    state.notify_data(),
                    state.taskbar_created,
                    state.visible,
                )
            })
        });
        let Some((menu, nid, taskbar_created, visible)) = snapshot else {
            // SAFETY: pass unhandled messages to the default window procedure.
            return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
        };
        if taskbar_created != 0 && msg == taskbar_created {
            if visible {
                // Explorer restarted and lost all icons; add ours again.
                // SAFETY: `nid` is a valid NOTIFYICONDATAW for this window.
                unsafe {
                    Shell_NotifyIconW(NIM_ADD, &nid);
                }
            }
            return 0;
        }
        if msg == TRAY_CALLBACK_MESSAGE {
            let event = (lparam as u32) & 0xffff;
            match event {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK | NIN_SELECT | NIN_KEYSELECT => {
                    (menu.on_show)();
                }
                WM_RBUTTONUP | WM_CONTEXTMENU => {
                    show_context_menu(hwnd, &menu);
                }
                _ => {}
            }
            return 0;
        }
        match msg {
            WM_CLOSE => {
                // SAFETY: closing our own window ends the message loop.
                unsafe {
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_DESTROY => {
                // SAFETY: remove the icon before the window handle goes away.
                unsafe {
                    if visible {
                        Shell_NotifyIconW(NIM_DELETE, &nid);
                    }
                    PostQuitMessage(0);
                }
                0
            }
            // SAFETY: all other messages use the default handling.
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    fn run_tray(options: TrayOptions, ready: mpsc::SyncSender<Result<isize, String>>) {
        let already_running = TRAY_STATE.lock().map(|g| g.is_some()).unwrap_or(true);
        if already_running {
            let _ = ready.send(Err("the tray icon is already running".to_string()));
            return;
        }
        // SAFETY: every Win32 call below uses valid buffers and handles for
        // the duration of the call; cleanup runs when the message loop ends.
        unsafe {
            let hinstance = GetModuleHandleW(null());
            if hinstance.is_null() {
                let _ = ready.send(Err("could not read the program instance".to_string()));
                return;
            }
            let class_name = wide_null(TRAY_CLASS);
            let window_title = wide_null(TRAY_TITLE);
            let cursor: HCURSOR = LoadCursorW(null_mut(), IDC_ARROW);
            let window_class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                style: 0,
                lpfnWndProc: Some(tray_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: null_mut(),
                hCursor: cursor,
                hbrBackground: null_mut(),
                lpszMenuName: null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: null_mut(),
            };
            // A second registration fails with ERROR_CLASS_ALREADY_EXISTS; the
            // existing class already uses the same window procedure.
            RegisterClassExW(&window_class);
            let taskbar_created = RegisterWindowMessageW(wide_null(TASKBAR_CREATED).as_ptr());
            let (icon, own_icon) = load_icon();
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                window_title.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinstance,
                null(),
            );
            if hwnd.is_null() {
                if own_icon {
                    DestroyIcon(icon);
                }
                let _ = ready.send(Err("could not create the tray icon window".to_string()));
                return;
            }
            let mut tooltip = [0u16; 128];
            fill_utf16(&mut tooltip, &options.tooltip);
            let state = TrayState {
                on_show: Arc::from(options.on_show),
                on_pause_all: Arc::from(options.on_pause_all),
                on_resume_all: Arc::from(options.on_resume_all),
                on_open_downloads: Arc::from(options.on_open_downloads),
                on_exit: Arc::from(options.on_exit),
                status: if options.status.is_empty() {
                    Vec::new()
                } else {
                    wide_null(&options.status)
                },
                show_label: wide_null(&options.show_label),
                pause_label: wide_null(&options.pause_label),
                resume_label: wide_null(&options.resume_label),
                open_downloads_label: wide_null(&options.open_downloads_label),
                exit_label: wide_null(&options.exit_label),
                taskbar_created,
                hwnd: hwnd as isize,
                icon: icon as isize,
                tooltip,
                visible: true,
            };
            let nid = state.notify_data();
            if let Ok(mut guard) = TRAY_STATE.lock() {
                *guard = Some(state);
            } else {
                DestroyWindow(hwnd);
                if own_icon {
                    DestroyIcon(icon);
                }
                let _ = ready.send(Err("could not store the tray icon state".to_string()));
                return;
            }
            if Shell_NotifyIconW(NIM_ADD, &nid) == 0 {
                DestroyWindow(hwnd);
                if let Ok(mut guard) = TRAY_STATE.lock() {
                    *guard = None;
                }
                if own_icon {
                    DestroyIcon(icon);
                }
                let _ = ready.send(Err("Windows did not accept the tray icon".to_string()));
                return;
            }
            let _ = ready.send(Ok(hwnd as isize));

            let mut message: MSG = zeroed();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            if let Ok(mut guard) = TRAY_STATE.lock() {
                *guard = None;
            }
            if own_icon {
                DestroyIcon(icon);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn tray_tooltip_fills_and_truncates_the_buffer() {
            let mut buffer = [1u16; 128];
            fill_utf16(&mut buffer, "OxidBit");
            assert_eq!(&buffer[..7], &[79, 120, 105, 100, 66, 105, 116]);
            assert_eq!(buffer[7], 0);
            assert!(buffer[8..].iter().all(|&unit| unit == 0));

            let long = "é".repeat(200);
            fill_utf16(&mut buffer, &long);
            assert_eq!(buffer[127], 0);
            assert!(buffer[0..127].iter().all(|&unit| unit == 0x00e9));
        }

        #[test]
        fn notification_buffers_truncate_and_terminate() {
            let mut title = [9u16; 64];
            fill_utf16(&mut title, &"t".repeat(100));
            assert_eq!(title[63], 0);
            assert!(title[..63].iter().all(|&unit| unit == b't' as u16));

            let mut body = [9u16; 256];
            fill_utf16(&mut body, &"b".repeat(300));
            assert_eq!(body[255], 0);
            assert!(body[..255].iter().all(|&unit| unit == b'b' as u16));
        }

        #[test]
        fn menu_command_ids_are_distinct() {
            let ids = [
                MENU_SHOW,
                MENU_PAUSE_ALL,
                MENU_RESUME_ALL,
                MENU_OPEN_DOWNLOADS,
                MENU_EXIT,
            ];
            for (index, id) in ids.iter().enumerate() {
                assert_ne!(*id, 0);
                assert!(ids[index + 1..].iter().all(|other| other != id));
            }
        }
    }
}
