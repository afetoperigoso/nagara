use super::{accessible, column, icon, row, style, subprocess};
use gtk::{gdk_pixbuf::Pixbuf, gio, glib, pango, prelude::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

const OUTPUT: &str = "@DEFAULT_AUDIO_SINK@";
const ART_SIZE: i32 = 42;

pub struct Media {
    pub widget: gtk::Box,
    title: gtk::Label,
    artist: gtk::Label,
    art: gtk::Image,
    playback: gtk::Image,
    url: RefCell<String>,
    polling: Cell<bool>,
}

impl Media {
    pub fn new() -> Rc<Self> {
        let widget = style(style(column(8), "card"), "media-card");
        widget.set_no_show_all(true);
        let header = row(10);
        let art = style(
            gtk::Image::from_icon_name(Some("audio-x-generic-symbolic"), gtk::IconSize::Menu),
            "media-note",
        );
        art.set_size_request(ART_SIZE, ART_SIZE);
        header.pack_start(&art, false, false, 0);
        let details = column(2);
        let title = detail("media-title");
        let artist = detail("media-artist");
        details.add(&title);
        details.add(&artist);
        header.pack_start(&details, true, true, 0);
        widget.add(&header);
        let controls = row(12);
        controls.set_halign(gtk::Align::Center);
        let (previous, _) = icon(
            "media-skip-backward-symbolic",
            "Faixa anterior",
            "media-action",
        );
        let (play, playback) = icon(
            "media-playback-start-symbolic",
            "Reproduzir ou pausar",
            "media-action",
        );
        let (next, _) = icon(
            "media-skip-forward-symbolic",
            "Próxima faixa",
            "media-action",
        );
        let media = Rc::new(Self {
            widget,
            title,
            artist,
            art,
            playback,
            url: RefCell::new(String::new()),
            polling: Cell::new(false),
        });
        for (button, action) in [(previous, "previous"), (play, "play-pause"), (next, "next")] {
            controls.add(&button);
            let weak = Rc::downgrade(&media);
            button.connect_clicked(move |_| {
                let weak = weak.clone();
                subprocess(&["playerctl", "--player=spotify", action], move |_| {
                    if let Some(media) = weak.upgrade() {
                        media.update();
                    }
                });
            });
        }
        media.widget.add(&controls);
        header.show_all();
        controls.show_all();
        media
    }

    pub fn update(self: &Rc<Self>) {
        if self.polling.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        let format = "{{status}}\n{{mpris:artUrl}}\n{{title}}\n{{artist}}";
        subprocess(
            &[
                "playerctl",
                "--player=spotify",
                "--format",
                format,
                "metadata",
            ],
            move |out| {
                let Some(media) = weak.upgrade() else { return };
                media.polling.set(false);
                let out = out
                    .as_deref()
                    .map(String::from_utf8_lossy)
                    .unwrap_or_default();
                let mut fields = out.splitn(4, '\n');
                let status = fields.next().unwrap_or_default();
                let art_url = fields.next().unwrap_or_default().trim();
                let title = fields.next().unwrap_or_default().trim();
                let artist = fields.next().unwrap_or_default();
                media.widget.set_visible(!title.is_empty());
                media.title.set_text(title);
                media
                    .artist
                    .set_text(&artist.split_whitespace().collect::<Vec<_>>().join(" "));
                let symbol = if status == "Playing" {
                    "media-playback-pause-symbolic"
                } else {
                    "media-playback-start-symbolic"
                };
                media
                    .playback
                    .set_from_icon_name(Some(symbol), gtk::IconSize::Menu);
                if media.url.borrow().as_str() != art_url {
                    media.load_art(art_url);
                }
            },
        );
    }

    fn load_art(self: &Rc<Self>, url: &str) {
        self.url.replace(url.into());
        self.art
            .set_from_icon_name(Some("audio-x-generic-symbolic"), gtk::IconSize::Menu);
        if !url.starts_with("https://i.scdn.co/") {
            return;
        }
        let requested = url.to_owned();
        let weak = Rc::downgrade(self);
        subprocess(
            &[
                "curl",
                "--silent",
                "--fail",
                "--proto",
                "=https",
                "--max-time",
                "6",
                "--max-filesize",
                "2500000",
                "--",
                url,
            ],
            move |out| {
                let Some(media) = weak.upgrade() else { return };
                if media.url.borrow().as_str() != requested {
                    return;
                }
                if let Some(out) = out {
                    let stream = gio::MemoryInputStream::from_bytes(&out);
                    if let Ok(art) = Pixbuf::from_stream_at_scale(
                        &stream,
                        ART_SIZE,
                        ART_SIZE,
                        true,
                        gio::Cancellable::NONE,
                    ) {
                        media.art.set_from_pixbuf(Some(&art));
                    }
                }
            },
        );
    }
}

fn detail(class: &str) -> gtk::Label {
    let label = style(gtk::Label::new(None), class);
    label.set_xalign(0.0);
    label.set_ellipsize(pango::EllipsizeMode::End);
    label
}

pub struct Volume {
    pub widget: gtk::Box,
    slider: gtk::Scale,
    value: gtk::Label,
    mute: gtk::Image,
    pending: RefCell<Option<glib::SourceId>>,
    applying: Cell<bool>,
    polling: Cell<bool>,
    refreshing: Cell<bool>,
}

impl Volume {
    pub fn new() -> Rc<Self> {
        let widget = style(style(column(4), "card"), "volume-card");
        let header = row(0);
        header.pack_start(&gtk::Label::new(Some("Volume")), false, false, 0);
        let value = style(gtk::Label::new(Some("—")), "metric-value");
        header.pack_end(&value, false, false, 0);
        widget.add(&header);
        let controls = row(8);
        let (button, mute) = icon(
            "audio-volume-high-symbolic",
            "Silenciar ou reativar",
            "volume-action",
        );
        controls.pack_start(&button, false, false, 0);
        let slider = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 100.0, 1.0);
        slider.set_draw_value(false);
        accessible(&slider, "Volume");
        controls.pack_start(&slider, true, true, 0);
        widget.add(&controls);
        widget.set_sensitive(false);

        let volume = Rc::new(Self {
            widget,
            slider,
            value,
            mute,
            pending: RefCell::new(None),
            applying: Cell::new(false),
            polling: Cell::new(false),
            refreshing: Cell::new(false),
        });
        let weak = Rc::downgrade(&volume);
        volume.slider.connect_value_changed(move |_| {
            if let Some(volume) = weak.upgrade() {
                if !volume.refreshing.get() {
                    volume.queue();
                }
            }
        });
        let weak = Rc::downgrade(&volume);
        button.connect_clicked(move |_| {
            let weak = weak.clone();
            subprocess(&["wpctl", "set-mute", OUTPUT, "toggle"], move |_| {
                if let Some(volume) = weak.upgrade() {
                    volume.update();
                }
            });
        });
        volume
    }

    pub fn update(self: &Rc<Self>) {
        if self.pending.borrow().is_some() || self.applying.get() || self.polling.replace(true) {
            return;
        }
        let weak = Rc::downgrade(self);
        subprocess(&["wpctl", "get-volume", OUTPUT], move |out| {
            let Some(volume) = weak.upgrade() else { return };
            volume.polling.set(false);
            if volume.pending.borrow().is_some() || volume.applying.get() {
                return;
            }
            let out = out
                .as_deref()
                .map(String::from_utf8_lossy)
                .unwrap_or_default();
            let Some(percent) = out
                .split_whitespace()
                .nth(1)
                .and_then(|raw| raw.parse::<f64>().ok())
                .filter(|value| value.is_finite())
            else {
                volume.widget.set_sensitive(false);
                volume.value.set_text("—");
                return;
            };
            let percent = percent * 100.0;
            let muted = out.contains("[MUTED]");
            volume.widget.set_sensitive(true);
            let label = if muted {
                "Mudo".into()
            } else {
                format!("{percent:.0}%")
            };
            volume.value.set_text(&label);
            let symbol = if muted {
                "audio-volume-muted-symbolic"
            } else {
                "audio-volume-high-symbolic"
            };
            volume
                .mute
                .set_from_icon_name(Some(symbol), gtk::IconSize::Menu);
            volume.refreshing.set(true);
            volume.slider.set_value(percent);
            volume.refreshing.set(false);
        });
    }

    fn queue(self: &Rc<Self>) {
        if let Some(id) = self.pending.take() {
            id.remove();
        }
        self.value.set_text(&format!("{:.0}%", self.slider.value()));
        let weak = Rc::downgrade(self);
        self.pending.replace(Some(glib::timeout_add_local_once(
            Duration::from_millis(100),
            move || {
                if let Some(volume) = weak.upgrade() {
                    volume.pending.take();
                    volume.commit();
                }
            },
        )));
    }

    fn commit(self: &Rc<Self>) {
        if self.applying.replace(true) {
            self.queue();
            return;
        }
        let value = format!("{:.0}%", self.slider.value());
        let weak = Rc::downgrade(self);
        subprocess(
            &["wpctl", "set-volume", "-l", "1", OUTPUT, &value],
            move |_| {
                if let Some(volume) = weak.upgrade() {
                    volume.applying.set(false);
                    volume.update();
                }
            },
        );
    }
}

impl Drop for Volume {
    fn drop(&mut self) {
        if let Some(id) = self.pending.take() {
            id.remove();
        }
    }
}
