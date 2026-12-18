#[path = "../abi.rs"]
mod abi;

use gtk::{cairo, gdk, gio, glib, prelude::*};
use gtk_layer_shell::LayerShell;
use std::{cell::RefCell, ffi::c_void, rc::Rc, time::Duration};

const DASHBOARD: &str = "local.nagara.Dashboard";
const MONITOR: &str = "panel-monitor";
const PANEL_OPEN: &str = "nagara-panel-open";
const HIDDEN: &str = "nagara-hidden";

struct Hover {
    root: gtk::Container,
    bar: glib::WeakRef<gtk::Window>,
    map_signal: RefCell<Option<glib::SignalHandlerId>>,
    bar_signals: RefCell<Vec<glib::SignalHandlerId>>,
    attach: RefCell<Option<glib::SourceId>>,
    hide: RefCell<Option<glib::SourceId>>,
    subscription: RefCell<Option<(gio::DBusConnection, gio::SignalSubscriptionId)>>,
    group: RefCell<Option<(gio::DBusActionGroup, Vec<glib::SignalHandlerId>)>>,
}

impl Hover {
    fn setup(root: gtk::Container) -> Rc<Self> {
        let state = Rc::new(Self {
            root,
            bar: glib::WeakRef::new(),
            map_signal: RefCell::default(),
            bar_signals: RefCell::default(),
            attach: RefCell::default(),
            hide: RefCell::default(),
            subscription: RefCell::default(),
            group: RefCell::default(),
        });
        let id = state
            .root
            .connect_map(glib::clone!(@weak state => move |_| state.queue_attach()));
        state.map_signal.replace(Some(id));
        state.queue_attach();
        state
    }

    fn queue_attach(self: &Rc<Self>) {
        if self.attach.borrow().is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        self.attach.replace(Some(glib::idle_add_local_once(move || {
            if let Some(state) = weak.upgrade() {
                state.attach.take();
                state.attach();
            }
        })));
    }

    fn attach(self: &Rc<Self>) {
        let Some(bar) = self.root.toplevel().and_downcast::<gtk::Window>() else {
            return;
        };
        if !bar.is_mapped() {
            return;
        }
        if self.bar.upgrade().is_none() {
            self.bar.set(Some(&bar));
            if bar.is_layer_window() {
                bar.set_exclusive_zone(-1);
            }
            bar.add_events(gdk::EventMask::ENTER_NOTIFY_MASK | gdk::EventMask::LEAVE_NOTIFY_MASK);
            self.bar_signals.replace(vec![
                bar.connect_enter_notify_event(
                    glib::clone!(@weak self as state => @default-return glib::Propagation::Proceed,
                    move |_, event| state.cross(event, true)),
                ),
                bar.connect_leave_notify_event(
                    glib::clone!(@weak self as state => @default-return glib::Propagation::Proceed,
                    move |_, event| state.cross(event, false)),
                ),
                bar.connect_size_allocate(glib::clone!(@weak self as state => move |bar, _| {
                    let style = bar.style_context();
                    if style.has_class(HIDDEN) || style.has_class(PANEL_OPEN) {
                        state.shape(bar, style.has_class(HIDDEN));
                    }
                })),
            ]);
            if self.subscription.borrow().is_none() {
                self.watch_panel();
            }
        }
        self.shape(&bar, true);
    }

    fn shape(&self, bar: &gtk::Window, hidden: bool) {
        if WidgetExt::window(bar).is_none() {
            return;
        }
        let style = bar.style_context();
        let width = bar.allocated_width().max(0);
        let mut left = 0;
        if style.has_class(PANEL_OPEN) {
            let mut cursor = Some(self.root.clone().upcast::<gtk::Widget>());
            while let Some(widget) = cursor {
                if widget == bar.clone().upcast::<gtk::Widget>() {
                    break;
                }
                if widget.style_context().has_class("modules-left") {
                    if let Some((x, _)) = widget.translate_coordinates(bar, 0, 0) {
                        left = (x + widget.allocated_width()).clamp(0, width);
                    }
                    break;
                }
                cursor = widget.parent();
            }
        }
        let region = (hidden || left != 0).then(|| {
            cairo::Region::create_rectangle(&cairo::RectangleInt::new(
                left,
                0,
                width - left,
                if hidden {
                    1
                } else {
                    bar.allocated_height().max(0)
                },
            ))
        });
        bar.input_shape_combine_region(region.as_ref());
        if hidden {
            style.add_class(HIDDEN);
        } else {
            style.remove_class(HIDDEN);
        }
    }

    fn stop_hide(&self) {
        if let Some(id) = self.hide.take() {
            id.remove();
        }
    }

    fn cross(self: &Rc<Self>, event: &gdk::EventCrossing, entered: bool) -> glib::Propagation {
        if event.detail() == gdk::NotifyType::Inferior || event.mode() != gdk::CrossingMode::Normal
        {
            return glib::Propagation::Proceed;
        }
        self.stop_hide();
        if entered {
            if let Some(bar) = self.bar.upgrade() {
                self.shape(&bar, false);
            }
        } else {
            let weak = Rc::downgrade(self);
            self.hide.replace(Some(glib::timeout_add_local(
                Duration::from_millis(80),
                move || {
                    let Some(state) = weak.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    if gtk::grab_get_current().is_some_and(|widget| widget.is::<gtk::MenuShell>()) {
                        return glib::ControlFlow::Continue;
                    }
                    state.hide.take();
                    if let Some(bar) = state.bar.upgrade() {
                        state.shape(&bar, true);
                    }
                    glib::ControlFlow::Break
                },
            )));
        }
        glib::Propagation::Proceed
    }

    fn watch_panel(self: &Rc<Self>) {
        let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
            return;
        };
        let id = bus.signal_subscribe(
            Some("org.freedesktop.DBus"),
            Some("org.freedesktop.DBus"),
            Some("NameOwnerChanged"),
            Some("/org/freedesktop/DBus"),
            Some(DASHBOARD),
            gio::DBusSignalFlags::NONE,
            glib::clone!(@weak self as state => move |bus, _, _, _, _, values| {
                if let Some((_, _, owner)) = values.get::<(String, String, String)>() {
                    state.load_panel(bus, &owner);
                }
            }),
        );
        self.subscription.replace(Some((bus.clone(), id)));
        self.load_panel(&bus, DASHBOARD);
    }

    fn load_panel(self: &Rc<Self>, bus: &gio::DBusConnection, owner: &str) {
        self.disconnect_panel();
        if !owner.is_empty() {
            let group = gio::DBusActionGroup::get(bus, Some(owner), "/local/nagara/Dashboard");
            let signals = vec![
                group.connect_action_added(
                    Some(MONITOR),
                    glib::clone!(@weak self as state => move |_, _| state.update_panel()),
                ),
                group.connect_action_state_changed(
                    Some(MONITOR),
                    glib::clone!(@weak self as state => move |_, _, _| state.update_panel()),
                ),
            ];
            self.group.replace(Some((group, signals)));
        }
        self.update_panel();
    }

    fn disconnect_panel(&self) {
        if let Some((group, signals)) = self.group.take() {
            for signal in signals {
                group.disconnect(signal);
            }
        }
    }

    fn update_panel(&self) {
        let Some(bar) = self.bar.upgrade() else {
            return;
        };
        let monitor = bar
            .monitor()
            .or_else(|| bar.display().monitor_at_window(&WidgetExt::window(&bar)?));
        let same_monitor = monitor.is_some_and(|monitor| {
            let area = monitor.geometry();
            let position = format!("{},{}", area.x(), area.y());
            self.group
                .borrow()
                .as_ref()
                .and_then(|(group, _)| group.action_state(MONITOR))
                .and_then(|value| value.get::<String>())
                .is_some_and(|value| value == position)
        });
        let style = bar.style_context();
        if same_monitor == style.has_class(PANEL_OPEN) {
            return;
        }
        self.stop_hide();
        if same_monitor {
            style.add_class(PANEL_OPEN);
        } else {
            style.remove_class(PANEL_OPEN);
        }
        self.shape(&bar, style.has_class(HIDDEN));
    }

    fn close(&self) {
        if let Some(id) = self.attach.take() {
            id.remove();
        }
        self.stop_hide();
        if let Some((bus, id)) = self.subscription.take() {
            bus.signal_unsubscribe(id);
        }
        self.disconnect_panel();
        if let Some(bar) = self.bar.upgrade() {
            for signal in self.bar_signals.take() {
                bar.disconnect(signal);
            }
            bar.style_context().remove_class(PANEL_OPEN);
            self.shape(&bar, false);
        }
        if let Some(id) = self.map_signal.take() {
            self.root.disconnect(id);
        }
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn wbcffi_init(
    info: *const abi::InitInfo,
    _: *const c_void,
    _: usize,
) -> *mut c_void {
    unsafe { abi::root(info) }
        .map(|root| Box::into_raw(Box::new(Hover::setup(root))).cast())
        .unwrap_or(std::ptr::null_mut())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn wbcffi_deinit(data: *mut c_void) {
    if !data.is_null() {
        // The pointer is a single instance previously allocated by wbcffi_init.
        let state = unsafe { Box::from_raw(data.cast::<Rc<Hover>>()) };
        state.close();
    }
}
