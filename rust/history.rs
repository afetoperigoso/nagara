use crate::{Paths, Result, theme};
use gtk::{gdk, gdk_pixbuf::Pixbuf, gio, glib, pango, prelude::*};
use gtk_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use regex::Regex;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ffi::OsStr,
    process::Command,
    rc::Rc,
    sync::LazyLock,
};

const PAGE: usize = 75;
const WIDTH: i32 = 72;
const HEIGHT: i32 = 48;
const IMAGE: &str = "image-x-generic-symbolic";
static MARKUP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</?(?:b|i|u|a|img)\b[^>]*>").unwrap());

struct Record {
    key: String,
    icon: &'static str,
    title: String,
    body: String,
}

struct Row {
    widget: gtk::ListBoxRow,
    index: usize,
    thumbnail: Option<gtk::Image>,
}

struct History {
    window: gtk::ApplicationWindow,
    listing: gtk::ListBox,
    placeholder: gtk::Label,
    scroll: gtk::ScrolledWindow,
    search: gtk::SearchBar,
    entry: gtk::SearchEntry,
    clipboard: bool,
    unavailable: bool,
    records: Vec<Record>,
    matches: RefCell<Vec<usize>>,
    rows: RefCell<Vec<Row>>,
    cache: RefCell<HashMap<usize, Option<Pixbuf>>>,
    thumbnail: RefCell<Option<gio::Subprocess>>,
    cancellable: gio::Cancellable,
    copying: Cell<bool>,
}

pub fn run(paths: &Paths, clipboard: bool) -> Result<i32> {
    gtk::init()?;
    let provider = theme::provider(paths, "history.css", "#nagara-history .history-frame", None)?;
    let id = if clipboard {
        "local.nagara.Clipboard"
    } else {
        "local.nagara.Notifications"
    };
    let app = gtk::Application::new(Some(id), gio::ApplicationFlags::empty());
    crate::register_dismiss(&app);
    app.connect_activate(move |app| {
        if let Some(window) = app.windows().first() {
            window.close();
            return;
        }
        gtk::StyleContext::add_provider_for_screen(
            &gdk::Screen::default().expect("GTK inicializado"),
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        History::show(app, clipboard);
    });
    Ok(i32::from(app.run_with_args(&["nagara"])))
}

fn clip_entries() -> Result<Vec<Record>> {
    let output = Command::new("timeout")
        .args(["3s", "cliphist", "list"])
        .output()?;
    if !output.status.success() {
        return Err("Histórico da área de transferência indisponível".into());
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (key, preview) = line.split_once('\t')?;
            if key.is_empty() || !key.bytes().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let binary = preview.starts_with("[[ binary data");
            let format = if preview.starts_with("RIFF") && preview.get(8..12) == Some("WEBP") {
                Some("WEBP")
            } else if matches!(preview.get(4..12), Some("ftypavif" | "ftypavis")) {
                Some("AVIF")
            } else {
                None
            };
            let lower = preview.to_ascii_lowercase();
            let image = format.is_some()
                || (binary
                    && lower
                        .split(|ch: char| !ch.is_ascii_alphanumeric())
                        .any(|word| {
                            matches!(
                                word,
                                "png"
                                    | "jpg"
                                    | "jpeg"
                                    | "webp"
                                    | "gif"
                                    | "bmp"
                                    | "tiff"
                                    | "tif"
                                    | "svg"
                                    | "ico"
                            )
                        }));
            let (icon, title, body) = if image || binary {
                let detail = format.unwrap_or(
                    preview
                        .trim_start_matches("[[ binary data")
                        .trim_end_matches("]]")
                        .trim(),
                );
                if image {
                    (IMAGE, "Imagem copiada", detail)
                } else {
                    ("text-x-generic-symbolic", "Arquivo copiado", detail)
                }
            } else {
                (
                    "edit-paste-symbolic",
                    if preview.is_empty() {
                        "Item copiado"
                    } else {
                        preview
                    },
                    "",
                )
            };
            Some(Record {
                key: key.into(),
                icon,
                title: title.into(),
                body: body.into(),
            })
        })
        .collect())
}

fn plain(text: &str) -> String {
    html_escape::decode_html_entities(&MARKUP.replace_all(text, ""))
        .trim()
        .replace('\0', "�")
}

fn notifications() -> Result<Vec<Record>> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let mut seen = HashSet::new();
    let mut records = Vec::new();
    let response_type = glib::VariantTy::new("(aa{sv})")?;
    for method in ["ListNotifications", "ListHistory"] {
        let reply = bus.call_sync(
            Some("org.freedesktop.Notifications"),
            "/fr/emersion/Mako",
            "fr.emersion.Mako",
            method,
            None,
            Some(response_type),
            gio::DBusCallFlags::NO_AUTO_START,
            1500,
            gio::Cancellable::NONE,
        )?;
        for item in reply.child_value(0).iter() {
            let message = glib::VariantDict::new(Some(&item));
            let Some(id) = message.lookup_value("id", None) else {
                continue;
            };
            if !seen.insert(id) {
                continue;
            }
            let get = |key| {
                message
                    .lookup::<String>(key)
                    .ok()
                    .flatten()
                    .unwrap_or_default()
            };
            let mut app = get("app-name");
            if app.is_empty() {
                app = "Notificação".into();
            }
            let mut title = plain(&get("summary"));
            if title.is_empty() {
                title.clone_from(&app);
            }
            records.push(Record {
                key: app,
                icon: "preferences-system-notifications-symbolic",
                title,
                body: plain(&get("body")),
            });
        }
    }
    Ok(records)
}

fn label(text: &str, class: &str, lines: i32) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label.set_line_wrap(lines > 1);
    label.set_line_wrap_mode(pango::WrapMode::WordChar);
    label.set_lines(lines);
    label.style_context().add_class(class);
    label
}

impl History {
    fn show(app: &gtk::Application, clipboard: bool) {
        let title = if clipboard {
            "Área de transferência"
        } else {
            "Notificações"
        };
        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(title)
            .decorated(false)
            .resizable(false)
            .build();
        window.set_widget_name("nagara-history");
        window.style_context().add_class(if clipboard {
            "clipboard"
        } else {
            "notifications"
        });
        if let Some(visual) = WidgetExt::screen(&window).and_then(|screen| screen.rgba_visual()) {
            window.set_visual(Some(&visual));
        }
        if gtk_layer_shell::is_supported() {
            window.init_layer_shell();
            window.set_namespace("launcher");
            window.set_layer(Layer::Overlay);
            window.set_keyboard_mode(KeyboardMode::Exclusive);
            if !clipboard {
                for (edge, margin) in [(Edge::Top, 40), (Edge::Right, 10)] {
                    window.set_anchor(edge, true);
                    window.set_layer_shell_margin(edge, margin);
                }
            }
        } else {
            window.set_position(gtk::WindowPosition::Center);
        }

        let frame = gtk::Box::new(gtk::Orientation::Vertical, if clipboard { 0 } else { 11 });
        frame.set_size_request(if clipboard { 520 } else { 398 }, -1);
        frame.style_context().add_class("history-frame");
        window.add(&frame);
        let search = gtk::SearchBar::new();
        let entry = gtk::SearchEntry::new();
        if clipboard {
            entry.set_placeholder_text(Some("Buscar no histórico"));
            entry.set_hexpand(true);
            search.connect_entry(&entry);
            search.add(&entry);
            frame.add(&search);
        } else {
            let header = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            header.pack_start(&label(title, "history-heading", 1), true, true, 0);
            let close =
                gtk::Button::from_icon_name(Some("window-close-symbolic"), gtk::IconSize::Menu);
            if let Some(accessible) = close.accessible() {
                accessible.set_name("Fechar notificações");
            }
            close.connect_clicked(glib::clone!(@weak window => move |_| window.close()));
            header.pack_end(&close, false, false, 0);
            frame.add(&header);
        }
        let listing = gtk::ListBox::new();
        listing.set_selection_mode(if clipboard {
            gtk::SelectionMode::Single
        } else {
            gtk::SelectionMode::None
        });
        let placeholder = label("", "history-empty", 1);
        listing.set_placeholder(Some(&placeholder));
        placeholder.show();
        let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_min_content_height(340);
        scroll.add(&listing);
        frame.add(&scroll);
        let records = if clipboard {
            clip_entries()
        } else {
            notifications()
        };
        let history = Rc::new(Self {
            window,
            listing,
            placeholder,
            scroll,
            search,
            entry,
            clipboard,
            unavailable: records.is_err(),
            records: records.unwrap_or_default(),
            matches: RefCell::default(),
            rows: RefCell::default(),
            cache: RefCell::default(),
            thumbnail: RefCell::default(),
            cancellable: gio::Cancellable::new(),
            copying: Cell::default(),
        });
        history.bind();
        history.filter();
        history.window.show_all();
        history.focus_list();
    }

    fn bind(self: &Rc<Self>) {
        self.window.connect_key_press_event(
            glib::clone!(@weak self as history => @default-return glib::Propagation::Proceed,
            move |_, event| history.key(event)),
        );
        self.scroll
            .connect_edge_reached(glib::clone!(@weak self as history => move |_, edge| {
                if edge == gtk::PositionType::Bottom { history.append_page(); }
            }));
        if self.clipboard {
            self.listing.connect_row_activated(
                glib::clone!(@weak self as history => move |_, row| history.copy(row.index())),
            );
            self.entry.connect_activate(glib::clone!(@weak self as history => move |_| {
                if let Some(row) = history.listing.selected_row().or_else(|| history.listing.row_at_index(0)) { history.copy(row.index()); }
            }));
            self.entry.connect_changed(glib::clone!(@weak self as history => move |entry| {
                history.filter();
                if entry.text().is_empty() && history.search.is_search_mode() { history.search.set_search_mode(false); }
            }));
            self.search.connect_notify_local(
                Some("search-mode-enabled"),
                glib::clone!(@weak self as history => move |_, _| history.focus_list()),
            );
            self.scroll.vadjustment().connect_value_changed(
                glib::clone!(@weak self as history => move |_| history.load_thumbnails()),
            );
            self.listing.connect_size_allocate(
                glib::clone!(@weak self as history => move |_, _| history.load_thumbnails()),
            );
            self.listing.connect_map(
                glib::clone!(@weak self as history => move |_| history.load_thumbnails()),
            );
        }
        let lifetime = RefCell::new(Some(Rc::clone(self)));
        self.window.connect_destroy(move |_| {
            if let Some(history) = lifetime.take() {
                history.cancellable.cancel();
                if let Some(process) = history.thumbnail.take() {
                    process.force_exit();
                }
            }
        });
    }

    fn focus_list(&self) {
        if self.clipboard && !self.search.is_search_mode() {
            if let Some(row) = self.listing.row_at_index(0) {
                row.grab_focus();
            }
        }
    }

    fn filter(&self) {
        for row in self.rows.take() {
            self.listing.remove(&row.widget);
        }
        let query = crate::catalog::folded(self.entry.text().trim());
        let matches = self
            .records
            .iter()
            .enumerate()
            .filter_map(|(index, record)| {
                (query.is_empty()
                    || crate::catalog::folded(&format!("{} {}", record.title, record.body))
                        .contains(&query))
                .then_some(index)
            })
            .collect();
        self.matches.replace(matches);
        self.placeholder.set_text(if self.unavailable {
            "Histórico indisponível"
        } else if !query.is_empty() {
            "Nenhum item encontrado"
        } else if self.clipboard {
            "Nenhum item copiado"
        } else {
            "Nenhuma notificação"
        });
        self.append_page();
    }

    fn append_page(&self) {
        let start = self.rows.borrow().len();
        let page: Vec<_> = self
            .matches
            .borrow()
            .iter()
            .skip(start)
            .take(PAGE)
            .copied()
            .collect();
        for index in page {
            let record = &self.records[index];
            let row = gtk::ListBoxRow::new();
            row.set_selectable(self.clipboard);
            row.set_activatable(self.clipboard);
            let card = gtk::Box::new(gtk::Orientation::Horizontal, 11);
            card.style_context().add_class("history-item");
            let image = gtk::Image::from_icon_name(Some(record.icon), gtk::IconSize::Menu);
            image.style_context().add_class("history-icon");
            image.set_valign(if self.clipboard {
                gtk::Align::Center
            } else {
                gtk::Align::Start
            });
            let thumbnail = (self.clipboard && record.icon == IMAGE).then(|| {
                image.style_context().add_class("history-thumbnail");
                image.set_size_request(WIDTH, HEIGHT);
                if let Some(Some(pixbuf)) = self.cache.borrow().get(&index) {
                    image.set_from_pixbuf(Some(pixbuf));
                }
                image.clone()
            });
            card.pack_start(&image, false, false, 0);
            let details = gtk::Box::new(gtk::Orientation::Vertical, 4);
            if !self.clipboard {
                details.add(&label(&record.key, "history-app", 1));
            }
            details.add(&label(
                &record.title,
                "history-title",
                if self.clipboard { 2 } else { 1 },
            ));
            if !record.body.is_empty() {
                details.add(&label(&record.body, "history-body", 3));
            }
            card.pack_start(&details, true, true, 0);
            row.add(&card);
            self.rows.borrow_mut().push(Row {
                widget: row.clone(),
                index,
                thumbnail,
            });
            self.listing.add(&row);
            row.show_all();
        }
    }

    fn load_thumbnails(self: &Rc<Self>) {
        if self.thumbnail.borrow().is_some()
            || self.cancellable.is_cancelled()
            || !self.listing.is_mapped()
        {
            return;
        }
        let scroll = self.scroll.vadjustment();
        let top = scroll.value() as i32;
        let bottom = top + scroll.page_size() as i32;
        let cache = self.cache.borrow();
        let rows = self.rows.borrow();
        let indices: Vec<_> = rows
            .iter()
            .filter_map(|row| {
                let area = row.widget.allocation();
                (row.thumbnail.is_some()
                    && !cache.contains_key(&row.index)
                    && area.y() + area.height() > top
                    && area.y() < bottom)
                    .then_some(row.index)
            })
            .collect();
        drop(cache);
        drop(rows);
        for index in indices {
            let key = &self.records[index].key;
            let args = [
                OsStr::new("timeout"),
                OsStr::new("3s"),
                OsStr::new("cliphist"),
                OsStr::new("decode"),
                OsStr::new(key),
            ];
            let Ok(process) = gio::Subprocess::newv(
                &args,
                gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
            ) else {
                self.cache.borrow_mut().insert(index, None);
                continue;
            };
            let Some(stream) = process.stdout_pipe() else {
                continue;
            };
            self.thumbnail.replace(Some(process));
            let weak = Rc::downgrade(self);
            let pipe = stream.clone();
            Pixbuf::from_stream_at_scale_async(
                &stream,
                WIDTH,
                HEIGHT,
                true,
                Some(&self.cancellable),
                move |result| {
                    let _ = pipe.close(gio::Cancellable::NONE);
                    let Some(history) = weak.upgrade() else {
                        return;
                    };
                    history.thumbnail.take();
                    if history.cancellable.is_cancelled() {
                        return;
                    }
                    let pixbuf = result.ok();
                    if let Some(image) = history
                        .rows
                        .borrow()
                        .iter()
                        .find(|row| row.index == index)
                        .and_then(|row| row.thumbnail.as_ref())
                    {
                        if let Some(pixbuf) = &pixbuf {
                            image.set_from_pixbuf(Some(pixbuf));
                        }
                    }
                    history.cache.borrow_mut().insert(index, pixbuf);
                    history.load_thumbnails();
                },
            );
            break;
        }
    }

    fn copy(self: &Rc<Self>, index: i32) {
        if self.copying.get() {
            return;
        }
        let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|index| self.rows.borrow().get(index).map(|row| row.index))
        else {
            return;
        };
        let key = &self.records[row].key;
        let args = ["timeout", "3s", "cliphist", "decode", key];
        let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
        let Ok(process) = gio::Subprocess::newv(&args.map(OsStr::new), flags) else {
            self.copy_failed();
            return;
        };
        self.copying.set(true);
        let weak = Rc::downgrade(self);
        let producer = process.clone();
        process.communicate_async(None, Some(&self.cancellable), move |result| {
            let Some(history) = weak.upgrade() else {
                return;
            };
            let Ok((Some(bytes), _)) = result else {
                history.copy_failed();
                return;
            };
            if !producer.is_successful() {
                history.copy_failed();
                return;
            }
            let args = ["timeout", "3s", "wl-copy"];
            let Ok(consumer) =
                gio::Subprocess::newv(&args.map(OsStr::new), gio::SubprocessFlags::STDIN_PIPE)
            else {
                history.copy_failed();
                return;
            };
            let weak = Rc::downgrade(&history);
            let status = consumer.clone();
            consumer.communicate_async(Some(&bytes), Some(&history.cancellable), move |result| {
                if let Some(history) = weak.upgrade() {
                    if result.is_ok() && status.is_successful() {
                        history.window.close();
                    } else {
                        history.copy_failed();
                    }
                }
            });
        });
    }

    fn copy_failed(&self) {
        self.copying.set(false);
        self.entry
            .set_placeholder_text(Some("Não foi possível copiar este item"));
    }

    fn key(&self, event: &gdk::EventKey) -> glib::Propagation {
        use gdk::keys::constants::*;
        use glib::Propagation::{Proceed, Stop};
        if event.keyval() == Escape {
            if self.clipboard && self.search.is_search_mode() {
                self.search.set_search_mode(false);
            } else {
                self.window.close();
            }
            return Stop;
        }
        if self.clipboard {
            if self.entry.has_focus() && event.keyval() == Down {
                if let Some(row) = self.listing.row_at_index(0) {
                    self.listing.select_row(Some(&row));
                    row.grab_focus();
                    return Stop;
                }
            }
            if self.search.handle_event(event) {
                return Stop;
            }
        }
        Proceed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_notification_markup_to_text() {
        assert_eq!(
            plain(" <b>Áudio</b> &amp; vídeo &#x1f3a7; "),
            "Áudio & vídeo 🎧"
        );
        assert_eq!(
            plain("<a href='https://example.com'>Detalhes</a>"),
            "Detalhes"
        );
    }
}
