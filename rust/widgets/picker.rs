use super::{
    art, pixbuf,
    store::{Application, Outcome, message},
};
use gtk::{gdk_pixbuf::Pixbuf, gio, pango, prelude::*};
use image::{RgbaImage, imageops::FilterType::Lanczos3};
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::LazyLock,
};

fn dialog(parent: &gtk::ApplicationWindow, title: &str, width: i32, height: i32) -> gtk::Dialog {
    let dialog = gtk::Dialog::builder()
        .transient_for(parent)
        .destroy_with_parent(true)
        .title(title)
        .modal(true)
        .use_header_bar(1)
        .default_width(width)
        .default_height(height)
        .build();
    dialog.set_widget_name("nagara-art-picker");
    dialog
}

pub(super) fn icon(info: &gio::AppInfo) -> String {
    let Some(icon) = info.icon() else {
        return String::new();
    };
    if let Some(icon) = icon.downcast_ref::<gio::FileIcon>() {
        return icon
            .file()
            .path()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
    }
    if let Some(icon) = icon.downcast_ref::<gio::ThemedIcon>() {
        return icon
            .names()
            .first()
            .map(ToString::to_string)
            .unwrap_or_default();
    }
    String::new()
}

fn gallery(games: BTreeMap<String, Application>) -> Vec<Application> {
    static STEAM_ID: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:steam_icon_|steam://rungameid/|steam://run/)(\d+)").unwrap()
    });
    let by_name: BTreeMap<_, _> = games
        .values()
        .map(|app| (crate::catalog::folded(&app.name), app))
        .collect();
    let mut used = BTreeSet::new();
    let mut result = Vec::new();
    for info in gio::AppInfo::all()
        .into_iter()
        .filter(|info| info.should_show())
    {
        let Some(desktop) = info.downcast_ref::<gio::DesktopAppInfo>() else {
            continue;
        };
        let name = info.display_name().to_string();
        let icon = icon(&info);
        let executable = info.commandline().unwrap_or_default();
        let command = format!("{icon} {}", executable.to_string_lossy());
        let game = STEAM_ID
            .captures(&command)
            .and_then(|matched| games.get(&matched[1]))
            .or_else(|| by_name.get(&crate::catalog::folded(&name)).copied());
        let steam = game.map(|app| app.steam.clone()).unwrap_or_default();
        if !steam.is_empty() {
            used.insert(steam.clone());
        }
        result.push(Application {
            name,
            icon,
            steam,
            folder: desktop
                .string("Path")
                .map(|path| path.to_string())
                .or_else(|| game.map(|app| app.folder.clone()))
                .unwrap_or_default(),
            desktop_id: desktop.id().map(|id| id.to_string()).unwrap_or_default(),
        });
    }
    result.extend(
        games
            .into_iter()
            .filter_map(|(id, app)| (!used.contains(&id)).then_some(app)),
    );
    result.sort_by_cached_key(|item| crate::catalog::folded(&item.name));
    result
}

fn shown_icon(name: &str, size: i32) -> gtk::Image {
    let picture = gtk::Image::new();
    if Path::new(name).is_absolute() {
        if let Ok(pixbuf) = Pixbuf::from_file_at_scale(name, size, size, true) {
            picture.set_from_pixbuf(Some(&pixbuf));
        }
    } else {
        picture.set_from_icon_name(
            Some(if name.is_empty() {
                "application-x-executable"
            } else {
                name
            }),
            gtk::IconSize::Dialog,
        );
        picture.set_pixel_size(size);
    }
    picture
}

pub(super) fn pick_application(
    parent: &gtk::ApplicationWindow,
    games: BTreeMap<String, Application>,
) -> Option<Application> {
    let apps = gallery(games);
    let dialog = dialog(parent, "Escolher aplicativo", 510, 450);
    dialog.add_button("Cancelar", gtk::ResponseType::Cancel);
    dialog.add_button("Escolher", gtk::ResponseType::Accept);
    let area = dialog.content_area();
    area.set_border_width(12);
    area.set_spacing(8);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Buscar aplicativo"));
    area.pack_start(&search, false, false, 0);
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    area.pack_start(&scroll, true, true, 0);
    let list = gtk::ListBox::new();
    list.set_activate_on_single_click(false);
    scroll.add(&list);
    let terms: Vec<_> = apps
        .iter()
        .map(|app| crate::catalog::folded(&app.name))
        .collect();
    for app in &apps {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_border_width(5);
        let image = shown_icon(&app.icon, 23);
        row.pack_start(&image, false, false, 0);
        let name = gtk::Label::new(Some(&app.name));
        name.set_halign(gtk::Align::Start);
        name.set_ellipsize(pango::EllipsizeMode::End);
        row.pack_start(&name, true, true, 0);
        list.add(&row);
    }
    search.connect_changed({
        let list = list.clone();
        move |search| {
            let query = crate::catalog::folded(search.text().trim());
            for (child, text) in list.children().iter().zip(&terms) {
                child.set_visible(query.split_whitespace().all(|word| text.contains(word)));
            }
            let first = first_visible(&list);
            list.select_row(first.as_ref());
        }
    });
    search.connect_activate({
        let dialog = dialog.downgrade();
        move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.response(gtk::ResponseType::Accept);
            }
        }
    });
    list.connect_row_activated({
        let dialog = dialog.downgrade();
        move |_, _| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.response(gtk::ResponseType::Accept);
            }
        }
    });
    dialog.show_all();
    list.select_row(first_visible(&list).as_ref());
    search.grab_focus();
    let response = dialog.run();
    let selected = list
        .selected_row()
        .filter(WidgetExt::is_visible)
        .or_else(|| first_visible(&list));
    dialog.close();
    (response == gtk::ResponseType::Accept).then_some(())?;
    apps.get(selected?.index() as usize).cloned()
}

fn first_visible(list: &gtk::ListBox) -> Option<gtk::ListBoxRow> {
    list.children()
        .into_iter()
        .find(WidgetExt::is_visible)
        .and_downcast()
}

pub(super) fn themed_image(app: &Application) -> Outcome<RgbaImage> {
    let fallback = || -> Outcome<Pixbuf> {
        gtk::IconTheme::default()
            .ok_or("Tema de ícones indisponível.")?
            .load_icon(
                "application-x-executable",
                192,
                gtk::IconLookupFlags::FORCE_SIZE,
            )
            .map_err(message)?
            .ok_or("Ícone indisponível.".into())
    };
    let pixbuf = if Path::new(&app.icon).is_absolute() {
        Pixbuf::from_file_at_scale(&app.icon, 192, 192, true).ok()
    } else {
        gtk::IconTheme::default().and_then(|theme| {
            theme
                .load_icon(&app.icon, 192, gtk::IconLookupFlags::FORCE_SIZE)
                .ok()
                .flatten()
        })
    }
    .map(Ok)
    .unwrap_or_else(fallback)?;
    art::decode(&pixbuf.save_to_bufferv("png", &[]).map_err(message)?)
}

pub(super) enum ArtAction {
    File,
    Search,
    Chosen(usize),
    Cancel,
}

pub(super) fn pick_art(
    parent: &gtk::ApplicationWindow,
    app: &Application,
    choices: &[art::Choice],
) -> ArtAction {
    let dialog = dialog(parent, &format!("Arte de {}", app.name), 550, 330);
    dialog.add_button("Cancelar", gtk::ResponseType::Cancel);
    dialog.add_button("Escolher imagem…", gtk::ResponseType::Other(1));
    dialog.add_button("Buscar arte on-line", gtk::ResponseType::Other(2));
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    let grid = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(3)
        .row_spacing(8)
        .column_spacing(8)
        .build();
    grid.set_border_width(12);
    scroll.add(&grid);
    dialog.content_area().pack_start(&scroll, true, true, 0);
    for (index, (title, image)) in choices.iter().enumerate() {
        let thumb = image::DynamicImage::ImageRgba8(image.clone())
            .resize(158, 90, Lanczos3)
            .into_rgba8();
        let image = gtk::Image::from_pixbuf(Some(&pixbuf(thumb)));
        image.set_size_request(145, 90);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        column.add(&image);
        let caption = gtk::Label::new(Some(title));
        caption.set_ellipsize(pango::EllipsizeMode::End);
        column.add(&caption);
        let button = gtk::Button::new();
        button.style_context().add_class("art-choice");
        button.add(&column);
        let dialog = dialog.downgrade();
        button.connect_clicked(move |_| {
            if let Some(dialog) = dialog.upgrade() {
                dialog.response(gtk::ResponseType::Other(10 + index as u16));
            }
        });
        grid.add(&button);
    }
    dialog.show_all();
    let response = dialog.run();
    dialog.close();
    match response {
        gtk::ResponseType::Other(1) => ArtAction::File,
        gtk::ResponseType::Other(2) => ArtAction::Search,
        gtk::ResponseType::Other(index)
            if (index as usize).saturating_sub(10) < choices.len() && index >= 10 =>
        {
            ArtAction::Chosen(index as usize - 10)
        }
        _ => ArtAction::Cancel,
    }
}

pub(super) fn online_query(
    parent: &gtk::ApplicationWindow,
    provider: &str,
    title: &str,
    note: &str,
) -> Option<(String, String)> {
    let dialog = dialog(parent, "Buscar arte de jogo", 425, -1);
    dialog.add_button("Voltar", gtk::ResponseType::Cancel);
    dialog.add_button("Buscar", gtk::ResponseType::Ok);
    dialog.set_default_response(gtk::ResponseType::Ok);
    let content = dialog.content_area();
    content.set_border_width(14);
    content.set_spacing(8);
    let provider_picker = gtk::ComboBoxText::new();
    provider_picker.append(Some("steam"), "Steam");
    provider_picker.append(Some("console"), "Jogos de console");
    provider_picker.set_active_id(Some(provider));
    content.add(&provider_picker);
    let entry = gtk::SearchEntry::new();
    entry.set_text(title);
    entry.set_placeholder_text(Some("Nome do jogo"));
    entry.set_activates_default(true);
    content.add(&entry);
    let help = gtk::Label::new(Some(if note.is_empty() {
        "Jogos de console também aceita links da PlayStation Store."
    } else {
        note
    }));
    help.set_line_wrap(true);
    help.set_xalign(0.0);
    content.add(&help);
    dialog.show_all();
    entry.grab_focus();
    let response = dialog.run();
    let title = entry.text().trim().to_owned();
    let provider = provider_picker.active_id()?.to_string();
    dialog.close();
    (response == gtk::ResponseType::Ok && !title.is_empty()).then_some((provider, title))
}

pub(super) fn steam(
    parent: &gtk::ApplicationWindow,
    choices: &[(String, String)],
) -> Option<String> {
    let dialog = dialog(parent, "Resultados na Steam", 435, -1);
    dialog.add_button("Voltar", gtk::ResponseType::Cancel);
    dialog.add_button("Buscar arte", gtk::ResponseType::Ok);
    let content = dialog.content_area();
    content.set_border_width(15);
    let picker = gtk::ComboBoxText::new();
    for (id, title) in choices {
        picker.append(Some(id), title);
    }
    picker.set_active(Some(0));
    content.add(&picker);
    dialog.show_all();
    let response = dialog.run();
    dialog.close();
    (response == gtk::ResponseType::Ok)
        .then(|| picker.active_id().map(|id| id.to_string()))
        .flatten()
}

pub(super) fn photo(parent: &gtk::ApplicationWindow) -> Option<PathBuf> {
    let picker = gtk::FileChooserNative::new(
        Some("Escolher imagem"),
        Some(parent),
        gtk::FileChooserAction::Open,
        Some("Usar imagem"),
        Some("Cancelar"),
    );
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Imagens"));
    for ext in art::RASTER {
        filter.add_pattern(&format!("*.{ext}"));
        filter.add_pattern(&format!("*.{}", ext.to_ascii_uppercase()));
    }
    picker.add_filter(filter);
    let response = picker.run();
    (response == gtk::ResponseType::Accept)
        .then(|| picker.filename())
        .flatten()
}
