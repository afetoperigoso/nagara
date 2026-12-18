#[path = "../abi.rs"]
mod abi;

use gtk::{gio, glib, prelude::*};
use serde_json::Value;
use std::{
    cell::RefCell,
    ffi::{OsStr, c_void},
    rc::Rc,
    time::Duration,
};

#[derive(PartialEq, Eq)]
struct Window {
    id: String,
    app_id: String,
    label: String,
}

struct Minimized {
    buttons: gtk::Box,
    windows: RefCell<Vec<Window>>,
    refresh: RefCell<Option<glib::SourceId>>,
    process: RefCell<Option<gio::Subprocess>>,
    cancel: gio::Cancellable,
}

impl Minimized {
    fn setup(root: gtk::Container) -> Rc<Self> {
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        buttons.set_widget_name("minimizadas");
        buttons.set_no_show_all(true);
        root.add(&buttons);
        let state = Rc::new(Self {
            buttons,
            windows: RefCell::default(),
            refresh: RefCell::default(),
            process: RefCell::default(),
            cancel: gio::Cancellable::new(),
        });
        state.refresh.replace(Some(glib::timeout_add_local(
            Duration::from_secs(2),
            glib::clone!(@weak state => @default-return glib::ControlFlow::Break, move || {
                state.refresh();
                glib::ControlFlow::Continue
            }),
        )));
        state.refresh();
        state
    }

    fn refresh(self: &Rc<Self>) {
        if self.process.borrow().is_some() {
            return;
        }
        let args = ["timeout", "0.2s", "umbriel", "windows", "--json"].map(OsStr::new);
        let flags = gio::SubprocessFlags::STDERR_SILENCE | gio::SubprocessFlags::STDOUT_PIPE;
        let Ok(process) = gio::Subprocess::newv(&args, flags) else {
            return;
        };
        self.process.replace(Some(process.clone()));
        process.communicate_utf8_async(None, Some(&self.cancel), glib::clone!(@weak self as state => move |result| {
            let child = state.process.take();
            if state.cancel.is_cancelled() || !child.is_some_and(|child| child.is_successful()) { return; }
            if let Ok((Some(data), _)) = result {
                if let Ok(list) = serde_json::from_str::<Vec<Value>>(&data) { state.update(list); }
            }
        }));
    }

    fn update(&self, windows: Vec<Value>) {
        let windows: Vec<_> = windows
            .into_iter()
            .filter_map(|window| {
                if window["minimized"].as_bool() != Some(true) {
                    return None;
                }
                let id = window["id"]
                    .as_str()
                    .filter(|id| !id.is_empty() && !id.contains('\0'))?
                    .to_owned();
                let app_id = window["app_id"].as_str().unwrap_or("").replace('\0', "");
                let title = window["title"].as_str().unwrap_or("").replace('\0', "");
                let label = if app_id == "LeagueClientUx" {
                    "League of Legends".into()
                } else if !title.is_empty() {
                    title
                } else if !app_id.is_empty() {
                    app_id.clone()
                } else {
                    "Janela".into()
                };
                Some(Window { id, app_id, label })
            })
            .collect();
        if windows == *self.windows.borrow() {
            return;
        }
        for child in self.buttons.children() {
            self.buttons.remove(&child);
        }
        for window in &windows {
            let button = gtk::Button::new();
            button.set_relief(gtk::ReliefStyle::None);
            button.set_can_focus(false);
            let image = gtk::Image::from_gicon(&icon(&window.app_id), gtk::IconSize::Menu);
            image.set_pixel_size(16);
            button.add(&image);
            if let Some(accessible) = button.accessible() {
                accessible.set_name(&window.label);
            }
            let id = window.id.clone();
            button.connect_clicked(move |_| {
                let args = ["umbriel", "msg", "window-focus", &id].map(OsStr::new);
                if let Err(error) =
                    gio::Subprocess::newv(&args, gio::SubprocessFlags::STDOUT_SILENCE)
                {
                    eprintln!("Nagara minimizadas: {error}");
                }
            });
            self.buttons.add(&button);
            button.show_all();
        }
        self.buttons.set_visible(!windows.is_empty());
        self.windows.replace(windows);
    }

    fn close(&self) {
        if let Some(source) = self.refresh.take() {
            source.remove();
        }
        self.cancel.cancel();
        if let Some(process) = self.process.take() {
            process.force_exit();
        }
        if let Some(parent) = self.buttons.parent().and_downcast::<gtk::Container>() {
            parent.remove(&self.buttons);
        }
    }
}

fn icon(app: &str) -> gio::Icon {
    let special = match app {
        "LeagueClientUx" | "LeagueofLegends" => Some("league.png"),
        "Riot Client" | "RiotClientServices" => Some("riot.png"),
        _ => None,
    };
    if let Some(filename) = special {
        let path = glib::user_config_dir().join("waybar").join(filename);
        if path.is_file() {
            return gio::FileIcon::new(&gio::File::for_path(path)).upcast();
        }
    } else if !app.is_empty() {
        let id = if app.ends_with(".desktop") {
            app.into()
        } else {
            format!("{app}.desktop")
        };
        if let Some(icon) = gio::DesktopAppInfo::new(&id).and_then(|desktop| desktop.icon()) {
            return icon;
        }
        if gtk::IconTheme::default().is_some_and(|theme| theme.has_icon(app)) {
            return gio::ThemedIcon::new(app).upcast();
        }
    }
    gio::ThemedIcon::new("window-restore-symbolic").upcast()
}

#[unsafe(no_mangle)]
unsafe extern "C" fn wbcffi_init(
    info: *const abi::InitInfo,
    _: *const c_void,
    _: usize,
) -> *mut c_void {
    unsafe { abi::root(info) }
        .map(|root| Box::into_raw(Box::new(Minimized::setup(root))).cast())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn wbcffi_deinit(data: *mut c_void) {
    if !data.is_null() {
        // The pointer is a single instance previously allocated by wbcffi_init.
        let state = unsafe { Box::from_raw(data.cast::<Rc<Minimized>>()) };
        state.close();
    }
}
