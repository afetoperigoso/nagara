use crate::{Paths, Result, catalog, theme};
use gtk::{gdk, gdk_pixbuf::Pixbuf, glib, prelude::*};
use gtk_layer_shell::{KeyboardMode, Layer, LayerShell};
use std::{
    cell::{Cell, RefCell},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};

fn images(root: &Path, current: &Path) -> Vec<(PathBuf, bool)> {
    let mut pending = vec![root.to_owned()];
    let current = current.canonicalize().ok();
    let mut result = Vec::new();
    while let Some(directory) = pending.pop() {
        let Ok(entries) = fs::read_dir(directory) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                pending.push(path);
            } else if path
                .extension()
                .and_then(|suffix| suffix.to_str())
                .is_some_and(|suffix| {
                    matches!(
                        suffix.to_ascii_lowercase().as_str(),
                        "png" | "jpg" | "jpeg" | "webp"
                    )
                })
                && path.is_file()
            {
                let active = current.is_some() && path.canonicalize().ok() == current;
                result.push((path, active));
            }
        }
    }
    result.sort_by_cached_key(|(path, active)| (!active, catalog::folded(&path.to_string_lossy())));
    result
}

pub fn choose(paths: &Paths, root: &Path, current: &Path) -> Result<Option<PathBuf>> {
    gtk::init()?;
    let window = gtk::Window::builder()
        .title("Papéis de parede")
        .decorated(false)
        .resizable(false)
        .build();
    window.set_widget_name("wallpaper-gallery");
    let screen = WidgetExt::screen(&window).ok_or("Tela indisponível")?;
    window.set_visual(screen.rgba_visual().as_ref());
    let css = theme::provider(paths, "gallery.css", "#wallpaper-gallery", None)?;
    gtk::StyleContext::add_provider_for_screen(
        &screen,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    if gtk_layer_shell::is_supported() {
        window.init_layer_shell();
        window.set_namespace("wallpaper-gallery");
        window.set_layer(Layer::Overlay);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
    } else {
        window.set_position(gtk::WindowPosition::Center);
    }

    let display = window.display();
    let width = (0..display.n_monitors())
        .filter_map(|index| display.monitor(index))
        .map(|monitor| {
            let area = monitor.workarea();
            ((area.width() - 92) / 4).min((area.height() - 156) * 4 / 9)
        })
        .fold(248, i32::min)
        .max(40);
    let height = width * 9 / 16;
    let scroll = gtk::ScrolledWindow::new(gtk::Adjustment::NONE, gtk::Adjustment::NONE);
    scroll.set_margin_top(15);
    scroll.set_margin_bottom(15);
    scroll.set_margin_start(15);
    scroll.set_margin_end(15);
    scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
    scroll.set_size_request(4 * (width + 6) + 24, 4 * (height + 6) + 24);
    window.add(&scroll);
    let grid = gtk::FlowBox::builder()
        .min_children_per_line(4)
        .max_children_per_line(4)
        .selection_mode(gtk::SelectionMode::None)
        .column_spacing(8)
        .row_spacing(8)
        .valign(gtk::Align::Start)
        .build();
    scroll.add(&grid);

    let candidates = images(root, current);
    if candidates.is_empty() {
        grid.add(&gtk::Label::new(Some("Nenhum wallpaper encontrado")));
    }
    let selection = Rc::new(RefCell::new(None));
    let event_loop = glib::MainLoop::new(None, false);
    window.connect_destroy(glib::clone!(@strong event_loop => move |_| event_loop.quit()));
    window.connect_key_press_event(|window, event| {
        if event.keyval() == gdk::keys::constants::Escape {
            window.close();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });

    let mut pending = candidates.into_iter();
    let root = root.to_owned();
    let complete = Rc::new(Cell::new(false));
    let loader = glib::idle_add_local(
        glib::clone!(@weak window, @weak grid, @strong selection, @strong complete =>
        @default-return glib::ControlFlow::Break, move || {
            if let Some((path, active)) = pending.next() {
                add_card(&window, &grid, &selection, &root, path, active, width, height);
                glib::ControlFlow::Continue
            } else {
                complete.set(true);
                glib::ControlFlow::Break
            }
        }),
    );
    window.show_all();
    event_loop.run();
    if !complete.get() {
        loader.remove();
    }
    gtk::StyleContext::remove_provider_for_screen(&screen, &css);
    Ok(selection.take())
}

#[allow(clippy::too_many_arguments)]
fn add_card(
    window: &gtk::Window,
    grid: &gtk::FlowBox,
    selection: &Rc<RefCell<Option<PathBuf>>>,
    root: &Path,
    path: PathBuf,
    active: bool,
    width: i32,
    height: i32,
) {
    use image::{GenericImageView, ImageDecoder, ImageReader, imageops::FilterType};
    let Ok(mut reader) = ImageReader::open(&path) else {
        return;
    };
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    reader.limits(limits);
    let Ok(mut decoder) = reader.into_decoder() else {
        return;
    };
    let orientation = decoder.orientation().ok();
    let Ok(mut photo) = image::DynamicImage::from_decoder(decoder) else {
        return;
    };
    if let Some(orientation) = orientation {
        photo.apply_orientation(orientation);
    }
    if photo.dimensions().0 == 0 || photo.dimensions().1 == 0 {
        return;
    }
    let preview = photo
        .resize_to_fill(width as u32, height as u32, FilterType::Triangle)
        .to_rgb8();
    let bytes = glib::Bytes::from_owned(preview.into_raw());
    let pixbuf = Pixbuf::from_bytes(
        &bytes,
        gtk::gdk_pixbuf::Colorspace::Rgb,
        false,
        8,
        width,
        height,
        width * 3,
    );
    let overlay = gtk::Overlay::new();
    overlay.add(&gtk::Image::from_pixbuf(Some(&pixbuf)));
    if active {
        let badge = gtk::Label::new(Some("✓"));
        badge.style_context().add_class("badge");
        badge.set_halign(gtk::Align::End);
        badge.set_valign(gtk::Align::Start);
        overlay.add_overlay(&badge);
    }
    let button = gtk::Button::new();
    let relative = path
        .strip_prefix(root)
        .unwrap_or(&path)
        .to_string_lossy()
        .replace('\0', "�");
    button.set_tooltip_text(Some(&relative));
    if let Some(a11y) = button.accessible() {
        a11y.set_name(&format!(
            "{}{}",
            relative,
            if active { " (atual)" } else { "" }
        ));
    }
    button.add(&overlay);
    button.connect_clicked(glib::clone!(@weak window, @strong selection => move |_| {
        selection.replace(Some(path.clone()));
        window.close();
    }));
    grid.add(&button);
    if let Some(child) = button.parent().and_downcast::<gtk::FlowBoxChild>() {
        child.set_can_focus(false);
        child.show_all();
        if child.index() == 0 {
            button.grab_focus();
        }
    }
}
