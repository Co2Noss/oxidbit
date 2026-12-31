//! Linux tray icon: StatusNotifierItem (`org.kde.StatusNotifierItem`) plus a
//! `com.canonical.dbusmenu` menu on the session bus, implemented with zbus.
//!
//! A background thread owns the D-Bus connection and serves both interfaces.
//! Failures to reach the session bus, register the well-known name or find a
//! `org.kde.StatusNotifierWatcher` host (for example a GNOME session without
//! the AppIndicator extension) return an error so the caller falls back to a
//! normal taskbar window instead of hiding with no visible tray icon.

use super::TrayOptions;
use crate::PlatformError;
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use zbus::blocking::Connection;
use zbus::fdo;
use zbus::interface;
use zbus::zvariant::{DynamicType, OwnedObjectPath, OwnedValue, Value};

const SNI_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const SNI_INTERFACE: &str = "org.kde.StatusNotifierItem";
const MENU_INTERFACE: &str = "com.canonical.dbusmenu";

const ID_STATUS: i32 = 1;
const ID_SEP_TOP: i32 = 2;
const ID_SHOW: i32 = 3;
const ID_PAUSE: i32 = 4;
const ID_RESUME: i32 = 5;
const ID_OPEN: i32 = 6;
const ID_SEP_BOTTOM: i32 = 7;
const ID_EXIT: i32 = 8;

type Callback = Arc<dyn Fn() + Send + Sync>;
type ItemProps = HashMap<String, OwnedValue>;
/// `(id, properties, children)` as used by `com.canonical.dbusmenu`.
type MenuLayout = (i32, ItemProps, Vec<OwnedValue>);
/// `GetLayout` reply: `(revision, layout)`.
type LayoutReply = (u32, MenuLayout);

struct Callbacks {
    on_show: Callback,
    on_pause_all: Callback,
    on_resume_all: Callback,
    on_open_downloads: Callback,
    on_exit: Callback,
}

struct Labels {
    show: String,
    pause: String,
    resume: String,
    open_downloads: String,
    exit: String,
}

struct SharedState {
    tooltip: String,
    status_line: String,
    visible: bool,
    revision: u32,
    labels: Labels,
}

struct TrayShared {
    state: Mutex<SharedState>,
    callbacks: Callbacks,
}

enum Command {
    SetTooltip(String),
    SetStatus(String),
    Notify { title: String, body: String },
    SetVisible(bool),
}

impl TrayShared {
    fn tooltip(&self) -> String {
        self.lock().tooltip.clone()
    }

    fn status(&self) -> &'static str {
        if self.lock().visible {
            "Active"
        } else {
            "Passive"
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SharedState> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    fn revision(&self) -> u32 {
        self.lock().revision
    }

    fn dispatch(&self, id: i32) {
        match id {
            ID_SHOW => (self.callbacks.on_show)(),
            ID_PAUSE => (self.callbacks.on_pause_all)(),
            ID_RESUME => (self.callbacks.on_resume_all)(),
            ID_OPEN => (self.callbacks.on_open_downloads)(),
            ID_EXIT => (self.callbacks.on_exit)(),
            _ => {}
        }
    }

    fn items(&self) -> Vec<MenuLayout> {
        let state = self.lock();
        let status_label = if state.status_line.trim().is_empty() {
            "OxidBit".to_string()
        } else {
            state.status_line.clone()
        };
        vec![
            (ID_STATUS, item_props(&status_label, false), Vec::new()),
            (ID_SEP_TOP, separator_props(), Vec::new()),
            (ID_SHOW, item_props(&state.labels.show, true), Vec::new()),
            (ID_PAUSE, item_props(&state.labels.pause, true), Vec::new()),
            (ID_RESUME, item_props(&state.labels.resume, true), Vec::new()),
            (ID_OPEN, item_props(&state.labels.open_downloads, true), Vec::new()),
            (ID_SEP_BOTTOM, separator_props(), Vec::new()),
            (ID_EXIT, item_props(&state.labels.exit, true), Vec::new()),
        ]
    }

    fn layout_children(&self) -> Vec<OwnedValue> {
        self.items()
            .into_iter()
            .filter_map(|layout| to_variant(layout).ok())
            .collect()
    }

    fn root_layout(&self) -> MenuLayout {
        (0, HashMap::new(), self.layout_children())
    }

    fn item_layout(&self, id: i32) -> Option<MenuLayout> {
        self.items().into_iter().find(|(item_id, _, _)| *item_id == id)
    }
}

fn own_value<T>(value: T) -> OwnedValue
where
    T: Into<Value<'static>> + DynamicType,
{
    Value::new(value)
        .try_into()
        .expect("basic tray menu value can always be owned")
}

fn to_variant<T>(value: T) -> zbus::zvariant::Result<OwnedValue>
where
    T: Into<Value<'static>> + DynamicType,
{
    Value::new(value).try_into()
}

fn item_props(label: &str, enabled: bool) -> ItemProps {
    let mut props = HashMap::new();
    props.insert("label".to_string(), own_value(label.to_string()));
    props.insert("enabled".to_string(), own_value(enabled));
    props.insert("visible".to_string(), own_value(true));
    props
}

fn separator_props() -> ItemProps {
    let mut props = HashMap::new();
    props.insert("type".to_string(), own_value("separator".to_string()));
    props.insert("visible".to_string(), own_value(true));
    props
}

fn menu_error(err: impl std::fmt::Display) -> fdo::Error {
    fdo::Error::Failed(err.to_string())
}

struct StatusNotifierItem {
    shared: Arc<TrayShared>,
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl StatusNotifierItem {
    #[zbus(property)]
    fn category(&self) -> String {
        "ApplicationStatus".to_string()
    }

    #[zbus(property)]
    fn id(&self) -> String {
        "oxidbit".to_string()
    }

    #[zbus(property)]
    fn title(&self) -> String {
        "OxidBit".to_string()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        self.shared.status().to_string()
    }

    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn icon_name(&self) -> String {
        // No freedesktop icon theme file is installed for "oxidbit"; an empty
        // name tells StatusNotifier hosts to use the embedded IconPixmap.
        String::new()
    }

    #[zbus(property)]
    fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        tray_icon_pixmaps()
    }

    // Optional SNI overlay/attention properties stay empty: the tray has no
    // overlay badge, attention icon or attention animation.
    #[zbus(property)]
    fn overlay_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn overlay_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_icon_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn attention_icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
        Vec::new()
    }

    #[zbus(property)]
    fn attention_movie_name(&self) -> String {
        String::new()
    }

    #[zbus(property)]
    fn tool_tip(&self) -> (String, Vec<(i32, i32, Vec<u8>)>, String, String) {
        (
            String::new(),
            tray_icon_pixmaps(),
            "OxidBit".to_string(),
            self.shared.tooltip(),
        )
    }

    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        OwnedObjectPath::try_from(MENU_PATH).expect("static menu path is valid")
    }

    fn context_menu(&self, _x: i32, _y: i32) {}

    fn activate(&self, _x: i32, _y: i32) {
        (self.shared.callbacks.on_show)();
    }

    fn secondary_activate(&self, _x: i32, _y: i32) {}

    fn scroll(&self, _delta: i32, _orientation: String) {}
}

struct MenuInterface {
    shared: Arc<TrayShared>,
}

#[interface(name = "com.canonical.dbusmenu")]
impl MenuInterface {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }

    #[zbus(property)]
    fn text_direction(&self) -> String {
        "ltr".to_string()
    }

    #[zbus(property)]
    fn status(&self) -> String {
        "normal".to_string()
    }

    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        Vec::new()
    }

    #[zbus(out_args("revision", "layout"))]
    fn get_layout(
        &self,
        parent_id: i32,
        _recursion_depth: i32,
        _property_names: Vec<String>,
    ) -> fdo::Result<LayoutReply> {
        let layout = if parent_id == 0 {
            self.shared.root_layout()
        } else {
            self.shared
                .item_layout(parent_id)
                .ok_or_else(|| menu_error(format!("unknown menu item {parent_id}")))?
        };
        Ok((self.shared.revision(), layout))
    }

    #[zbus(out_args("revision", "properties"))]
    fn get_group_properties(
        &self,
        ids: Vec<i32>,
        _property_names: Vec<String>,
    ) -> fdo::Result<(u32, Vec<(i32, ItemProps)>)> {
        let items = self.shared.items();
        let mut properties = Vec::new();
        if ids.is_empty() {
            for (id, props, _) in items {
                properties.push((id, props));
            }
        } else {
            for id in ids {
                if let Some((_, props, _)) = items.iter().find(|(item_id, _, _)| *item_id == id) {
                    properties.push((id, props.clone()));
                }
            }
        }
        Ok((self.shared.revision(), properties))
    }

    fn get_property(&self, id: i32, name: String) -> fdo::Result<OwnedValue> {
        let item = self
            .shared
            .item_layout(id)
            .ok_or_else(|| menu_error(format!("unknown menu item {id}")))?;
        item.1
            .get(&name)
            .cloned()
            .ok_or_else(|| menu_error(format!("unknown property {name}")))
    }

    fn event(
        &self,
        id: i32,
        event_id: String,
        _data: OwnedValue,
        _timestamp: u32,
    ) -> fdo::Result<()> {
        if event_id == "clicked" {
            self.shared.dispatch(id);
        }
        Ok(())
    }

    #[zbus(out_args("need_update"))]
    fn about_to_show(&self, _id: i32) -> fdo::Result<bool> {
        Ok(false)
    }

    #[zbus(out_args("updates_needed", "id_errors"))]
    fn about_to_show_group(&self, _ids: Vec<i32>) -> fdo::Result<(Vec<i32>, Vec<i32>)> {
        Ok((Vec::new(), Vec::new()))
    }
}

// OxidBit icon pixels for StatusNotifierItem `IconPixmap`: ARGB32 in network
// byte order. These raw files are high-quality bicubic resizes of the 256x256
// `assets/oxidbit-icon.png` to 16x16, 24x24 and 32x32 with a transparent
// background; regenerate them if the logo changes.
const ICON_16: &[u8] = include_bytes!("tray_icon_16.argb");
const ICON_24: &[u8] = include_bytes!("tray_icon_24.argb");
const ICON_32: &[u8] = include_bytes!("tray_icon_32.argb");

const _: () = {
    assert!(ICON_16.len() == 16 * 16 * 4);
    assert!(ICON_24.len() == 24 * 24 * 4);
    assert!(ICON_32.len() == 32 * 32 * 4);
};

fn tray_icon_pixmaps() -> Vec<(i32, i32, Vec<u8>)> {
    vec![
        (16, 16, ICON_16.to_vec()),
        (24, 24, ICON_24.to_vec()),
        (32, 32, ICON_32.to_vec()),
    ]
}

fn tooltip_value(tooltip: &str) -> Value<'static> {
    Value::from((
        String::new(),
        tray_icon_pixmaps(),
        "OxidBit".to_string(),
        tooltip.to_string(),
    ))
}

fn emit_properties_changed(conn: &Connection, property: &str, value: Value<'static>) {
    let mut changed: HashMap<String, Value<'static>> = HashMap::new();
    changed.insert(property.to_string(), value);
    // Best effort: signal listeners that a StatusNotifierItem property changed.
    let _ = conn.emit_signal(
        None::<&str>,
        SNI_PATH,
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
        &(
            SNI_INTERFACE,
            changed,
            Vec::<String>::new(),
        ),
    );
}

fn send_notification(conn: &Connection, title: &str, body: &str) {
    let hints: HashMap<String, Value<'static>> = HashMap::new();
    // Best effort: the desktop may have no notification daemon.
    let _ = conn.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "OxidBit".to_string(),
            0u32,
            "oxidbit".to_string(),
            title.to_string(),
            body.to_string(),
            Vec::<String>::new(),
            hints,
            -1i32,
        ),
    );
}

fn build_shared(options: TrayOptions) -> Arc<TrayShared> {
    Arc::new(TrayShared {
        state: Mutex::new(SharedState {
            tooltip: options.tooltip,
            status_line: options.status,
            visible: true,
            revision: 1,
            labels: Labels {
                show: options.show_label,
                pause: options.pause_label,
                resume: options.resume_label,
                open_downloads: options.open_downloads_label,
                exit: options.exit_label,
            },
        }),
        callbacks: Callbacks {
            on_show: Arc::from(options.on_show),
            on_pause_all: Arc::from(options.on_pause_all),
            on_resume_all: Arc::from(options.on_resume_all),
            on_open_downloads: Arc::from(options.on_open_downloads),
            on_exit: Arc::from(options.on_exit),
        },
    })
}

fn run_tray(
    options: TrayOptions,
    rx: Receiver<Command>,
    ready: mpsc::SyncSender<Result<(), String>>,
) {
    let shared = build_shared(options);
    let conn = match Connection::session() {
        Ok(conn) => conn,
        Err(err) => {
            let _ = ready.send(Err(format!("could not connect to the session bus: {err}")));
            return;
        }
    };
    let sni = StatusNotifierItem {
        shared: Arc::clone(&shared),
    };
    let menu = MenuInterface {
        shared: Arc::clone(&shared),
    };
    if let Err(err) = conn.object_server().at(SNI_PATH, sni) {
        let _ = ready.send(Err(format!("could not export the tray item: {err}")));
        return;
    }
    if let Err(err) = conn.object_server().at(MENU_PATH, menu) {
        let _ = ready.send(Err(format!("could not export the tray menu: {err}")));
        return;
    }
    let service_name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
    if let Err(err) = conn.request_name(service_name.as_str()) {
        let _ = ready.send(Err(format!("could not own the tray bus name: {err}")));
        return;
    }
    // Without a StatusNotifierWatcher host (for example stock GNOME without
    // the AppIndicator extension) the item has no visible icon, so fail and
    // let the app keep taskbar minimize and close-to-exit behavior.
    if let Err(err) = conn.call_method(
        Some("org.kde.StatusNotifierWatcher"),
        "/StatusNotifierWatcher",
        Some("org.kde.StatusNotifierWatcher"),
        "RegisterStatusNotifierItem",
        &(service_name.as_str(),),
    ) {
        let _ = ready.send(Err(format!(
            "no desktop StatusNotifierWatcher is available: {err}"
        )));
        return;
    }
    if ready.send(Ok(())).is_err() {
        return;
    }
    while let Ok(command) = rx.recv() {
        match command {
            Command::SetTooltip(text) => {
                shared.lock().tooltip = text.clone();
                emit_properties_changed(&conn, "ToolTip", tooltip_value(&text));
                let _ = conn.emit_signal(
                    None::<&str>,
                    SNI_PATH,
                    SNI_INTERFACE,
                    "NewToolTip",
                    &(),
                );
            }
            Command::SetStatus(text) => {
                let revision = {
                    let mut state = shared.lock();
                    state.status_line = text;
                    state.revision = state.revision.wrapping_add(1).max(1);
                    state.revision
                };
                // dbusmenu hosts cache the layout until LayoutUpdated arrives.
                let _ = conn.emit_signal(
                    None::<&str>,
                    MENU_PATH,
                    MENU_INTERFACE,
                    "LayoutUpdated",
                    &(revision, 0i32),
                );
            }
            Command::SetVisible(visible) => {
                shared.lock().visible = visible;
                let status = if visible { "Active" } else { "Passive" };
                emit_properties_changed(&conn, "Status", Value::from(status.to_string()));
                let _ = conn.emit_signal(
                    None::<&str>,
                    SNI_PATH,
                    SNI_INTERFACE,
                    "NewStatus",
                    &status.to_string(),
                );
            }
            Command::Notify { title, body } => send_notification(&conn, &title, &body),
        }
    }
    // Dropping the connection removes both exported objects from the bus.
    drop(shared);
    drop(conn);
}

/// Handle owned by the app. Dropping it closes the channel and waits for the
/// D-Bus thread to stop.
pub(super) struct Inner {
    tx: Option<Sender<Command>>,
    thread: Option<JoinHandle<()>>,
}

impl Inner {
    pub(super) fn spawn(options: TrayOptions) -> Result<Self, PlatformError> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let thread = thread::Builder::new()
            .name("oxidbit-tray".to_string())
            .spawn(move || run_tray(options, rx, ready_tx))
            .map_err(|err| {
                PlatformError::Unsupported(format!("could not start the tray icon thread: {err}"))
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                tx: Some(tx),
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

    fn send(&self, command: Command) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(command);
        }
    }

    pub(super) fn set_tooltip(&self, tooltip: &str) {
        self.send(Command::SetTooltip(tooltip.to_string()));
    }

    pub(super) fn set_status(&self, status: &str) {
        self.send(Command::SetStatus(status.to_string()));
    }

    pub(super) fn notify(&self, title: &str, body: &str) -> bool {
        let Some(tx) = &self.tx else {
            return false;
        };
        tx.send(Command::Notify {
            title: title.to_string(),
            body: body.to_string(),
        })
        .is_ok()
    }

    pub(super) fn set_visible(&self, visible: bool) {
        self.send(Command::SetVisible(visible));
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
