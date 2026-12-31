//! macOS tray icon: an `NSStatusItem` with an `NSMenu`.
//!
//! AppKit is used through the Objective-C runtime directly so no extra crates
//! are required. Menu callbacks are delivered by a small Objective-C target
//! object created at runtime; its action method looks up the Rust callbacks in
//! a global table. UI work is dispatched to the main queue when it is called
//! from another thread.
//!
//! The icon uses the running application's icon image, with a text fallback.
//! `notify` uses the deprecated `NSUserNotification` API on a best-effort
//! basis; desktops that ignore it still keep tooltip, status and menu working.

use super::TrayOptions;
use crate::PlatformError;
use std::ffi::CString;
use std::os::raw::{c_char, c_int, c_void};
use std::ptr::null_mut;
use std::sync::{Arc, Mutex};

type Callback = Arc<dyn Fn() + Send + Sync>;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    /// Referenced only so the linker loads AppKit for the NSStatusItem classes.
    #[allow(dead_code)]
    fn NSApplicationLoad() -> i8;
}

#[link(name = "objc")]
unsafe extern "C" {
    fn objc_getClass(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> *mut c_void;
    fn objc_allocateClassPair(
        superclass: *mut c_void,
        name: *const c_char,
        extra_bytes: usize,
    ) -> *mut c_void;
    fn objc_registerClassPair(cls: *mut c_void);
    fn class_addMethod(
        cls: *mut c_void,
        name: *const c_void,
        imp: *const c_void,
        types: *const c_char,
    ) -> i8;
    fn objc_msgSend();
}

// On Apple platforms the dispatch functions live in libSystem (libdispatch
// is re-exported there). `dispatch_get_main_queue()` is an inline function in
// the SDK headers, not an exported symbol; the real symbol is the global
// `_dispatch_main_q` object.
#[repr(C)]
struct DispatchObject {
    _private: [u8; 0],
}

#[link(name = "System", kind = "dylib")]
unsafe extern "C" {
    static _dispatch_main_q: DispatchObject;
    fn dispatch_async_f(
        queue: *mut c_void,
        context: *mut c_void,
        work: unsafe extern "C" fn(*mut c_void),
    );
    fn dispatch_sync_f(
        queue: *mut c_void,
        context: *mut c_void,
        work: unsafe extern "C" fn(*mut c_void),
    );
    fn pthread_main_np() -> c_int;
}

const TARGET_CLASS: &str = "OxidBitTrayTarget";
const MENU_TAG_SHOW: isize = 1;
const MENU_TAG_PAUSE: isize = 2;
const MENU_TAG_RESUME: isize = 3;
const MENU_TAG_OPEN: isize = 4;
const MENU_TAG_EXIT: isize = 5;

/// Wrapper so raw Objective-C handles can live in a `static Mutex`.
#[derive(Clone, Copy)]
struct MainPtr(*mut c_void);

// SAFETY: the pointers are only ever dereferenced on the main thread.
unsafe impl Send for MainPtr {}

struct Callbacks {
    on_show: Callback,
    on_pause_all: Callback,
    on_resume_all: Callback,
    on_open_downloads: Callback,
    on_exit: Callback,
}

struct Ui {
    status_item: MainPtr,
    status_menu_item: MainPtr,
    button: MainPtr,
}

static MAC_UI: Mutex<Option<Ui>> = Mutex::new(None);
static MAC_CALLBACKS: Mutex<Option<Callbacks>> = Mutex::new(None);

enum Command {
    SetTooltip(String),
    SetStatus(String),
    SetVisible(bool),
    Notify { title: String, body: String },
    Teardown,
}

fn on_main_thread() -> bool {
    // SAFETY: pthread_main_np has no preconditions.
    unsafe { pthread_main_np() != 0 }
}

fn main_queue() -> *mut c_void {
    // SAFETY: `_dispatch_main_q` is the valid main-queue object exported by
    // libSystem; `dispatch_async_f`/`dispatch_sync_f` accept this pointer.
    unsafe { std::ptr::addr_of!(_dispatch_main_q) as *mut c_void }
}

unsafe fn selector(name: &str) -> *mut c_void {
    let c = CString::new(name).expect("selector has no NUL");
    // SAFETY: `c` is a valid NUL-terminated C string.
    unsafe { sel_registerName(c.as_ptr()) }
}

unsafe fn objc_class(name: &str) -> *mut c_void {
    let c = CString::new(name).expect("class name has no NUL");
    // SAFETY: `c` is a valid NUL-terminated C string.
    unsafe { objc_getClass(c.as_ptr()) }
}

unsafe fn msg_ptr0(obj: *mut c_void, sel: *mut c_void) -> *mut c_void {
    // SAFETY: the selector's method takes no arguments and returns an object pointer.
    let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { f(obj, sel) }
}

unsafe fn msg_ptr0_isize(obj: *mut c_void, sel: *mut c_void) -> isize {
    // SAFETY: the selector's method takes no arguments and returns NSInteger.
    let f: unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { f(obj, sel) }
}

unsafe fn msg_ptr1_ptr(obj: *mut c_void, sel: *mut c_void, arg: *mut c_void) -> *mut c_void {
    // SAFETY: the selector's method takes one object pointer and returns an object pointer.
    let f: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> *mut c_void =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { f(obj, sel, arg) }
}

unsafe fn msg_ptr1_ptr_void(obj: *mut c_void, sel: *mut c_void, arg: *mut c_void) {
    // SAFETY: the selector's method takes one pointer argument and returns void.
    let f: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { f(obj, sel, arg) };
}

unsafe fn msg_ptr1_isize_void(obj: *mut c_void, sel: *mut c_void, arg: isize) {
    // SAFETY: the selector's method takes one NSInteger argument and returns void.
    let f: unsafe extern "C" fn(*mut c_void, *mut c_void, isize) =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { f(obj, sel, arg) };
}

unsafe fn msg_ptr1_i8_void(obj: *mut c_void, sel: *mut c_void, arg: i8) {
    // SAFETY: the selector's method takes one BOOL argument and returns void.
    let f: unsafe extern "C" fn(*mut c_void, *mut c_void, i8) =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { f(obj, sel, arg) };
}

unsafe fn msg_ptr_size_void(obj: *mut c_void, sel: *mut c_void, size: CGSize) {
    // SAFETY: the selector's method takes one NSSize argument and returns void.
    let f: unsafe extern "C" fn(*mut c_void, *mut c_void, CGSize) =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { f(obj, sel, size) };
}

unsafe fn msg_f64_ptr(obj: *mut c_void, sel: *mut c_void, arg: f64) -> *mut c_void {
    // SAFETY: the selector's method takes one CGFloat argument and returns an object pointer.
    let f: unsafe extern "C" fn(*mut c_void, *mut c_void, f64) -> *mut c_void =
        unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { f(obj, sel, arg) }
}

unsafe fn msg_init_menu_item(
    obj: *mut c_void,
    sel: *mut c_void,
    title: *mut c_void,
    action: *mut c_void,
    key: *mut c_void,
) -> *mut c_void {
    // SAFETY: `initWithTitle:action:keyEquivalent:` takes three pointer arguments.
    let f: unsafe extern "C" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *mut c_void,
    ) -> *mut c_void = unsafe { std::mem::transmute(objc_msgSend as unsafe extern "C" fn()) };
    unsafe { f(obj, sel, title, action, key) }
}

/// Create an owned (`alloc` + `initWithUTF8String:`) NSString. NUL bytes are
/// cut because the Objective-C API takes a C string.
unsafe fn ns_string(text: &str) -> *mut c_void {
    let bytes = text.as_bytes();
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let c = CString::new(&bytes[..end]).unwrap_or_else(|_| CString::new("").unwrap());
    // SAFETY: the class and selector are valid, and `c` is a valid C string.
    unsafe {
        let allocated = msg_ptr0(objc_class("NSString"), selector("alloc"));
        if allocated.is_null() {
            return null_mut();
        }
        msg_ptr1_ptr(
            allocated,
            selector("initWithUTF8String:"),
            c.as_ptr() as *mut c_void,
        )
    }
}

unsafe fn ensure_target_class() -> *mut c_void {
    // SAFETY: Objective-C runtime calls with valid C strings and function pointers.
    unsafe {
        let existing = objc_class(TARGET_CLASS);
        if !existing.is_null() {
            return existing;
        }
        let superclass = objc_class("NSObject");
        if superclass.is_null() {
            return null_mut();
        }
        let name = CString::new(TARGET_CLASS).expect("class name has no NUL");
        let cls = objc_allocateClassPair(superclass, name.as_ptr(), 0);
        if cls.is_null() {
            return null_mut();
        }
        let types = CString::new("v@:@").expect("type encoding has no NUL");
        let imp: unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) = tray_clicked;
        class_addMethod(
            cls,
            selector("menuClicked:"),
            imp as *const c_void,
            types.as_ptr(),
        );
        objc_registerClassPair(cls);
        cls
    }
}

unsafe extern "C" fn tray_clicked(_this: *mut c_void, _cmd: *mut c_void, sender: *mut c_void) {
    if sender.is_null() {
        return;
    }
    // SAFETY: `sender` is the NSMenuItem passed by AppKit on the main thread.
    let tag = unsafe { msg_ptr0_isize(sender, selector("tag")) };
    let callback = {
        let guard = MAC_CALLBACKS
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        guard.as_ref().and_then(|callbacks| match tag {
            MENU_TAG_SHOW => Some(Arc::clone(&callbacks.on_show)),
            MENU_TAG_PAUSE => Some(Arc::clone(&callbacks.on_pause_all)),
            MENU_TAG_RESUME => Some(Arc::clone(&callbacks.on_resume_all)),
            MENU_TAG_OPEN => Some(Arc::clone(&callbacks.on_open_downloads)),
            MENU_TAG_EXIT => Some(Arc::clone(&callbacks.on_exit)),
            _ => None,
        })
    };
    if let Some(callback) = callback {
        callback();
    }
}

unsafe fn add_menu_item(
    menu: *mut c_void,
    title: &str,
    target: *mut c_void,
    action: *mut c_void,
    tag: isize,
    enabled: bool,
) -> *mut c_void {
    // SAFETY: all handles come from AppKit calls in this module.
    unsafe {
        let allocated = msg_ptr0(objc_class("NSMenuItem"), selector("alloc"));
        if allocated.is_null() {
            return null_mut();
        }
        let item = msg_init_menu_item(
            allocated,
            selector("initWithTitle:action:keyEquivalent:"),
            ns_string(title),
            action,
            ns_string(""),
        );
        if item.is_null() {
            return null_mut();
        }
        if !target.is_null() {
            msg_ptr1_ptr_void(item, selector("setTarget:"), target);
        }
        msg_ptr1_isize_void(item, selector("setTag:"), tag);
        msg_ptr1_i8_void(item, selector("setEnabled:"), i8::from(enabled));
        msg_ptr1_ptr_void(menu, selector("addItem:"), item);
        item
    }
}

unsafe fn add_separator(menu: *mut c_void) {
    // SAFETY: `menu` is an NSMenu and `separatorItem` returns an NSMenuItem.
    unsafe {
        let separator = msg_ptr0(objc_class("NSMenuItem"), selector("separatorItem"));
        if !separator.is_null() {
            msg_ptr1_ptr_void(menu, selector("addItem:"), separator);
        }
    }
}

struct UiPointers {
    status_item: *mut c_void,
    status_menu_item: *mut c_void,
    button: *mut c_void,
}

fn current_ui() -> Option<UiPointers> {
    let guard = MAC_UI.lock().unwrap_or_else(|err| err.into_inner());
    guard.as_ref().map(|ui| UiPointers {
        status_item: ui.status_item.0,
        status_menu_item: ui.status_menu_item.0,
        button: ui.button.0,
    })
}

unsafe fn deliver_notification(title: &str, body: &str) {
    // SAFETY: AppKit/Foundation calls on the main thread with owned strings.
    unsafe {
        let notification_class = objc_class("NSUserNotification");
        let center_class = objc_class("NSUserNotificationCenter");
        if notification_class.is_null() || center_class.is_null() {
            return;
        }
        let allocated = msg_ptr0(notification_class, selector("alloc"));
        if allocated.is_null() {
            return;
        }
        let notification = msg_ptr0(allocated, selector("init"));
        if notification.is_null() {
            return;
        }
        msg_ptr1_ptr_void(notification, selector("setTitle:"), ns_string(title));
        msg_ptr1_ptr_void(
            notification,
            selector("setInformativeText:"),
            ns_string(body),
        );
        let center = msg_ptr0(
            center_class,
            selector("defaultUserNotificationCenter"),
        );
        if !center.is_null() {
            msg_ptr1_ptr_void(center, selector("deliverNotification:"), notification);
        }
    }
}

fn apply_command(command: Command) {
    match command {
        Command::SetTooltip(text) => {
            if let Some(ui) = current_ui() {
                if !ui.button.is_null() {
                    // SAFETY: called on the main thread with a valid NSStatusBarButton.
                    unsafe {
                        msg_ptr1_ptr_void(ui.button, selector("setToolTip:"), ns_string(&text));
                    }
                }
            }
        }
        Command::SetStatus(text) => {
            if let Some(ui) = current_ui() {
                if !ui.status_menu_item.is_null() {
                    let label = if text.trim().is_empty() {
                        "OxidBit"
                    } else {
                        text.as_str()
                    };
                    // SAFETY: called on the main thread with a valid NSMenuItem.
                    unsafe {
                        msg_ptr1_ptr_void(
                            ui.status_menu_item,
                            selector("setTitle:"),
                            ns_string(label),
                        );
                    }
                }
            }
        }
        Command::SetVisible(visible) => {
            if let Some(ui) = current_ui() {
                if !ui.status_item.is_null() {
                    // SAFETY: called on the main thread with a valid NSStatusItem.
                    unsafe {
                        msg_ptr1_i8_void(
                            ui.status_item,
                            selector("setVisible:"),
                            i8::from(visible),
                        );
                    }
                }
            }
        }
        Command::Notify { title, body } => {
            // SAFETY: called on the main thread.
            unsafe {
                deliver_notification(&title, &body);
            }
        }
        Command::Teardown => {
            if let Some(ui) = current_ui() {
                if !ui.status_item.is_null() {
                    // SAFETY: called on the main thread; removes our status item.
                    unsafe {
                        let bar = msg_ptr0(objc_class("NSStatusBar"), selector("systemStatusBar"));
                        if !bar.is_null() {
                            msg_ptr1_ptr_void(
                                bar,
                                selector("removeStatusItem:"),
                                ui.status_item,
                            );
                        }
                        // Balance the retain taken when the item was created.
                        let _ = msg_ptr0(ui.status_item, selector("release"));
                    }
                }
            }
            *MAC_UI.lock().unwrap_or_else(|err| err.into_inner()) = None;
            *MAC_CALLBACKS.lock().unwrap_or_else(|err| err.into_inner()) = None;
        }
    }
}

unsafe extern "C" fn run_command(context: *mut c_void) {
    // SAFETY: `context` is a Box<Command> created by `dispatch_command`.
    let command = unsafe { Box::from_raw(context as *mut Command) };
    apply_command(*command);
}

fn dispatch_command(command: Command) {
    if on_main_thread() {
        apply_command(command);
        return;
    }
    let raw = Box::into_raw(Box::new(command)) as *mut c_void;
    // SAFETY: the main queue runs `run_command` with the heap pointer we pass.
    unsafe {
        dispatch_async_f(main_queue(), raw, run_command);
    }
}

/// Create the status item and menu. Must run on the main thread.
unsafe fn setup(options: TrayOptions) -> Result<(), String> {
    let TrayOptions {
        tooltip,
        status,
        show_label,
        pause_label,
        resume_label,
        open_downloads_label,
        exit_label,
        on_show,
        on_pause_all,
        on_resume_all,
        on_open_downloads,
        on_exit,
    } = options;
    *MAC_CALLBACKS.lock().unwrap_or_else(|err| err.into_inner()) = Some(Callbacks {
        on_show: Arc::from(on_show),
        on_pause_all: Arc::from(on_pause_all),
        on_resume_all: Arc::from(on_resume_all),
        on_open_downloads: Arc::from(on_open_downloads),
        on_exit: Arc::from(on_exit),
    });
    // SAFETY: called on the main thread; all objects are AppKit objects.
    unsafe {
        let _ = msg_ptr0(objc_class("NSApplication"), selector("sharedApplication"));
        let status_bar = msg_ptr0(objc_class("NSStatusBar"), selector("systemStatusBar"));
        if status_bar.is_null() {
            *MAC_CALLBACKS.lock().unwrap_or_else(|err| err.into_inner()) = None;
            return Err("the macOS status bar is not available".to_string());
        }
        // NSVariableStatusItemLength is -1.0.
        let status_item = msg_f64_ptr(status_bar, selector("statusItemWithLength:"), -1.0);
        if status_item.is_null() {
            *MAC_CALLBACKS.lock().unwrap_or_else(|err| err.into_inner()) = None;
            return Err("could not create the macOS status item".to_string());
        }
        // `statusItemWithLength:` returns an autoreleased object; retain it so
        // it outlives the autorelease pool until Teardown releases it.
        let _ = msg_ptr0(status_item, selector("retain"));
        let button = msg_ptr0(status_item, selector("button"));
        if !button.is_null() {
            let app = msg_ptr0(objc_class("NSApplication"), selector("sharedApplication"));
            let image = if app.is_null() {
                null_mut()
            } else {
                msg_ptr0(app, selector("applicationIconImage"))
            };
            if !image.is_null() {
                msg_ptr_size_void(
                    image,
                    selector("setSize:"),
                    CGSize {
                        width: 18.0,
                        height: 18.0,
                    },
                );
                msg_ptr1_ptr_void(button, selector("setImage:"), image);
            } else {
                msg_ptr1_ptr_void(button, selector("setTitle:"), ns_string("OxidBit"));
            }
            msg_ptr1_ptr_void(button, selector("setToolTip:"), ns_string(&tooltip));
        }
        let target = {
            let cls = ensure_target_class();
            if cls.is_null() {
                null_mut()
            } else {
                let allocated = msg_ptr0(cls, selector("alloc"));
                if allocated.is_null() {
                    null_mut()
                } else {
                    msg_ptr0(allocated, selector("init"))
                }
            }
        };
        let menu = {
            let allocated = msg_ptr0(objc_class("NSMenu"), selector("alloc"));
            if allocated.is_null() {
                null_mut()
            } else {
                msg_ptr1_ptr(
                    allocated,
                    selector("initWithTitle:"),
                    ns_string(""),
                )
            }
        };
        if menu.is_null() {
            msg_ptr1_ptr_void(status_bar, selector("removeStatusItem:"), status_item);
            let _ = msg_ptr0(status_item, selector("release"));
            *MAC_CALLBACKS.lock().unwrap_or_else(|err| err.into_inner()) = None;
            return Err("could not create the macOS tray menu".to_string());
        }
        let action = selector("menuClicked:");
        let status_label = if status.trim().is_empty() {
            "OxidBit"
        } else {
            status.as_str()
        };
        let status_menu_item = add_menu_item(menu, status_label, null_mut(), null_mut(), 0, false);
        add_separator(menu);
        add_menu_item(menu, &show_label, target, action, MENU_TAG_SHOW, true);
        add_menu_item(menu, &pause_label, target, action, MENU_TAG_PAUSE, true);
        add_menu_item(menu, &resume_label, target, action, MENU_TAG_RESUME, true);
        add_menu_item(menu, &open_downloads_label, target, action, MENU_TAG_OPEN, true);
        add_separator(menu);
        add_menu_item(menu, &exit_label, target, action, MENU_TAG_EXIT, true);
        msg_ptr1_ptr_void(status_item, selector("setMenu:"), menu);
        *MAC_UI.lock().unwrap_or_else(|err| err.into_inner()) = Some(Ui {
            status_item: MainPtr(status_item),
            status_menu_item: MainPtr(status_menu_item),
            button: MainPtr(button),
        });
    }
    Ok(())
}

struct SetupCtx {
    options: Option<TrayOptions>,
    result: Option<Result<(), String>>,
}

unsafe extern "C" fn setup_on_main(context: *mut c_void) {
    // SAFETY: `context` points to the stack-allocated SetupCtx during dispatch_sync_f.
    let ctx = unsafe { &mut *(context as *mut SetupCtx) };
    if let Some(options) = ctx.options.take() {
        // SAFETY: dispatch_sync_f runs this on the main queue.
        ctx.result = Some(unsafe { setup(options) });
    }
}

/// Handle owned by the app. Dropping it removes the status item and clears
/// the callback table.
pub(super) struct Inner;

impl Inner {
    pub(super) fn spawn(options: TrayOptions) -> Result<Self, PlatformError> {
        let result = if on_main_thread() {
            // SAFETY: we are on the main thread.
            unsafe { setup(options) }
        } else {
            let mut ctx = SetupCtx {
                options: Some(options),
                result: None,
            };
            // SAFETY: `ctx` stays alive until dispatch_sync_f returns.
            unsafe {
                dispatch_sync_f(
                    main_queue(),
                    &mut ctx as *mut SetupCtx as *mut c_void,
                    setup_on_main,
                );
            }
            ctx.result
                .unwrap_or_else(|| Err("the tray setup did not run".to_string()))
        };
        match result {
            Ok(()) => Ok(Self),
            Err(err) => Err(PlatformError::Unsupported(err)),
        }
    }

    pub(super) fn set_tooltip(&self, tooltip: &str) {
        dispatch_command(Command::SetTooltip(tooltip.to_string()));
    }

    pub(super) fn set_status(&self, status: &str) {
        dispatch_command(Command::SetStatus(status.to_string()));
    }

    pub(super) fn notify(&self, title: &str, body: &str) -> bool {
        dispatch_command(Command::Notify {
            title: title.to_string(),
            body: body.to_string(),
        });
        true
    }

    pub(super) fn set_visible(&self, visible: bool) {
        dispatch_command(Command::SetVisible(visible));
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        dispatch_command(Command::Teardown);
    }
}
