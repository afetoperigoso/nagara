use super::{accessible, column, icon, row, style};
use gtk::{gio, glib, prelude::*};
use serde_json::{Value, json};
use std::{
    cell::{Cell, RefCell},
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

const MONTHS: [&str; 12] = [
    "Janeiro",
    "Fevereiro",
    "Março",
    "Abril",
    "Maio",
    "Junho",
    "Julho",
    "Agosto",
    "Setembro",
    "Outubro",
    "Novembro",
    "Dezembro",
];
const DAYS: [&str; 7] = super::DAYS;

pub fn calendar() -> gtk::Box {
    let widget = style(style(column(8), "card"), "calendar-card");
    let header = row(0);
    let title = style(gtk::Label::new(None), "month");
    let (prev, _) = icon("go-previous-symbolic", "Mês anterior", "month-arrow");
    let (next, _) = icon("go-next-symbolic", "Próximo mês", "month-arrow");
    header.pack_start(&prev, false, false, 0);
    header.pack_start(&title, true, true, 0);
    header.pack_start(&next, false, false, 0);
    widget.add(&header);
    let grid = gtk::Grid::builder()
        .column_homogeneous(true)
        .column_spacing(3)
        .row_spacing(3)
        .build();
    widget.add(&grid);
    let Ok(now) = glib::DateTime::now_local() else {
        return widget;
    };
    let month = Rc::new(Cell::new(now.year() * 12 + now.month() - 1));
    render_calendar(&title, &grid, month.get());
    for (button, direction) in [(prev, -1), (next, 1)] {
        let month = month.clone();
        let title = title.clone();
        let grid = grid.clone();
        button.connect_clicked(move |_| {
            let offset = (month.get() + direction).clamp(12, 9999 * 12 + 11);
            month.set(offset);
            render_calendar(&title, &grid, offset);
        });
    }
    widget
}

fn render_calendar(title: &gtk::Label, grid: &gtk::Grid, offset: i32) {
    let year = offset.div_euclid(12);
    let month = offset.rem_euclid(12) + 1;
    title.set_text(&format!("{} {year}", MONTHS[(month - 1) as usize]));
    for child in grid.children() {
        grid.remove(&child);
    }
    for (col, name) in DAYS.iter().enumerate() {
        grid.attach(
            &style(gtk::Label::new(Some(name)), "weekday"),
            col as i32,
            0,
            1,
            1,
        );
    }
    let Ok(first) = glib::DateTime::from_local(year, month, 1, 12, 0, 0.0) else {
        return;
    };
    let Ok(start) = first.add_days(-(first.day_of_week() - 1)) else {
        return;
    };
    let today = glib::DateTime::now_local().ok();
    for index in 0..42 {
        let Ok(date) = start.add_days(index) else {
            break;
        };
        if index % 7 == 0 && date.month() != month && index > 0 {
            break;
        }
        let label = style(
            gtk::Label::new(Some(&date.day_of_month().to_string())),
            "day",
        );
        label.set_halign(gtk::Align::Center);
        if today
            .as_ref()
            .is_some_and(|now| now.year() == date.year() && now.day_of_year() == date.day_of_year())
        {
            label.style_context().add_class("today");
            accessible(&label, &format!("{}, hoje", date.day_of_month()));
        } else if date.month() != month {
            label.style_context().add_class("other-month");
        }
        grid.attach(&label, index % 7, index / 7 + 1, 1, 1);
    }
    grid.show_all();
}

struct Meter {
    value: gtk::Label,
    progress: gtk::ProgressBar,
}

impl Meter {
    fn new(group: &gtk::Box, name: &str) -> Self {
        let meter = column(5);
        let header = row(0);
        header.pack_start(&gtk::Label::new(Some(name)), false, false, 0);
        let value = style(gtk::Label::new(Some("—")), "metric-value");
        header.pack_end(&value, false, false, 0);
        meter.add(&header);
        let progress = gtk::ProgressBar::new();
        accessible(&progress, name);
        meter.add(&progress);
        group.add(&meter);
        Self { value, progress }
    }

    fn set(&self, usage: f64) {
        if usage.is_finite() {
            let usage = usage.clamp(0.0, 1.0);
            self.value.set_text(&format!("{:.0}%", usage * 100.0));
            self.progress.set_fraction(usage);
        }
    }
}

pub struct Stats {
    pub widget: gtk::Box,
    cpu: Meter,
    ram: Meter,
    sample: Cell<Option<(u64, u64)>>,
    temperatures: Vec<(&'static str, PathBuf, gtk::Label)>,
}

impl Stats {
    pub fn new() -> Self {
        let widget = style(style(column(10), "card"), "stats-card");
        let group = row(12);
        group.set_homogeneous(true);
        let cpu = Meter::new(&group, "CPU");
        let ram = Meter::new(&group, "RAM");
        widget.add(&group);
        let group = style(row(12), "temperatures");
        group.set_homogeneous(true);
        let mut temperatures = Vec::new();
        let sensors = fs::read_dir("/sys/class/hwmon")
            .into_iter()
            .flatten()
            .flatten();
        for sensor in sensors {
            let path = sensor.path();
            let reading = path.join("temp1_input");
            if !reading.is_file() {
                continue;
            }
            let kind = match fs::read_to_string(path.join("name"))
                .unwrap_or_default()
                .trim()
            {
                "k10temp" | "coretemp" => "CPU",
                "amdgpu" => "GPU",
                _ => continue,
            };
            if temperatures.iter().any(|(name, _, _)| *name == kind) {
                continue;
            }
            let label = gtk::Label::new(None);
            label.set_xalign(0.0);
            group.add(&label);
            temperatures.push((kind, reading, label));
        }
        if !temperatures.is_empty() {
            widget.add(&group);
        }
        Self {
            widget,
            cpu,
            ram,
            sample: Cell::new(cpu_times()),
            temperatures,
        }
    }

    pub fn update(&self) {
        if let Some((total, idle)) = cpu_times() {
            if let Some((before, idle_before)) = self.sample.replace(Some((total, idle))) {
                if total > before && idle >= idle_before {
                    self.cpu
                        .set(1.0 - (idle - idle_before) as f64 / (total - before) as f64);
                }
            }
        }
        if let Ok(data) = fs::read_to_string("/proc/meminfo") {
            if let Some(use_fraction) = memory_usage(&data) {
                self.ram.set(use_fraction);
            }
        }
        for (name, reading, label) in &self.temperatures {
            let text = match value(reading) {
                Some(milli) => format!("{name}  {:.0} °C", milli / 1000.0),
                None => format!("{name}  —"),
            };
            label.set_text(&text);
        }
    }
}

fn value(path: &Path) -> Option<f64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn memory_usage(data: &str) -> Option<f64> {
    let read = |key| {
        data.lines()
            .find_map(|line| line.strip_prefix(key))?
            .split_whitespace()
            .next()?
            .parse::<f64>()
            .ok()
    };
    let total = read("MemTotal:")?;
    let available = read("MemAvailable:")?;
    (total > 0.0).then(|| 1.0 - available / total)
}

fn cpu_times() -> Option<(u64, u64)> {
    let data = fs::read_to_string("/proc/stat").ok()?;
    let times = data
        .lines()
        .next()?
        .split_whitespace()
        .skip(1)
        .take(8)
        .map(str::parse::<u64>)
        .collect::<std::result::Result<Vec<_>, _>>()
        .ok()?;
    Some((times.iter().sum(), times.get(3)? + times.get(4)?))
}

fn query(mut request: Value, command: &str) -> Option<Value> {
    request["cmd"] = command.into();
    let socket = std::env::var_os("UMBRIEL_SOCKET")?;
    let mut stream = UnixStream::connect(socket).ok()?;
    let cap = Some(Duration::from_millis(60));
    stream.set_read_timeout(cap).ok()?;
    stream.set_write_timeout(cap).ok()?;
    serde_json::to_writer(&mut stream, &request).ok()?;
    stream.write_all(b"\n").ok()?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).ok()?;
    serde_json::from_str::<Value>(&reply)
        .ok()?
        .get("ok")
        .cloned()
}

fn list(command: &str) -> Vec<Value> {
    query(json!({}), command)
        .and_then(|list| list.as_array().cloned())
        .unwrap_or_default()
}

pub struct Output {
    pub position: (i32, i32),
    pub name: String,
    workspace: Value,
    usable: Value,
}

pub fn focused_output() -> Option<Output> {
    let workspace = list("workspaces")
        .into_iter()
        .find(|space| space["focused"] == true)?;
    let output = list("outputs")
        .into_iter()
        .find(|output| output["name"] == workspace["output"])?;
    let position = (
        output["position"]["x"].as_i64()? as i32,
        output["position"]["y"].as_i64()? as i32,
    );
    let usable = output["usable_area"].clone();
    let name = output["name"].as_str()?.to_owned();
    Some(Output {
        position,
        name,
        workspace,
        usable,
    })
}

impl Output {
    pub fn wants_strip(&self) -> bool {
        self.workspace["layout"] == "scrolling"
            && self.workspace["window_count"]
                .as_u64()
                .is_some_and(|count| count >= 2)
    }
}

struct Shift {
    original: Value,
    delta: i64,
}

pub struct WorkspaceEffects {
    output: Option<Output>,
    scrolling: Option<(Value, Value)>,
    shifted: RefCell<Vec<Shift>>,
}

impl WorkspaceEffects {
    pub fn new(output: Option<Output>) -> Rc<Self> {
        let scrolling = output.as_ref().and_then(column_anchor);
        Rc::new(Self {
            output,
            scrolling,
            shifted: RefCell::new(Vec::new()),
        })
    }

    pub fn center_column(&self, app: Option<&gtk::Application>) {
        let Some((space_id, window_id)) = self.scrolling.clone() else {
            return;
        };
        // Center once after the panel geometry settles. Serial IPC round trips
        // on every frame would block GTK and repeatedly restart the column animation.
        let hold = app.map(|app| app.hold());
        glib::MainContext::default().spawn_local(async move {
            let _hold = hold;
            let _ = gio::spawn_blocking(move || {
                if list("workspaces").iter().any(|space| {
                    space["focused"] == true
                        && space["id"] == space_id
                        && space["focused_window"] == window_id
                }) {
                    query(json!({ "action": "column-center" }), "action");
                }
            })
            .await;
        });
    }

    pub fn shift_stacking(&self, inset: i32) {
        let Some(output) = &self.output else { return };
        if output.workspace["layout"] != "stacking" || !self.shifted.borrow().is_empty() {
            return;
        }
        let left = output.usable["x"].as_i64().unwrap_or_default();
        let right = left + output.usable["width"].as_i64().unwrap_or_default();
        let windows: Vec<_> = list("windows")
            .into_iter()
            .filter(|window| {
                window["workspace"] == output.workspace["id"]
                    && window["floating"] == true
                    && window["visible"] == true
                    && [
                        "pinned",
                        "fullscreen",
                        "maximized",
                        "minimized",
                        "scratchpad",
                        "parent",
                        "region",
                    ]
                    .into_iter()
                    .all(|key| absent(&window[key]))
            })
            .collect();
        let Some(minimum) = windows
            .iter()
            .filter_map(|window| window["x"].as_i64())
            .min()
        else {
            return;
        };
        let available = windows
            .iter()
            .filter_map(|window| {
                Some(right - window["x"].as_i64()? - (window["w"].as_i64()? / 4).clamp(10, 75))
            })
            .min()
            .unwrap_or(0);
        let delta = (left + i64::from(inset) - minimum).min(available);
        if delta <= 0 {
            return;
        }
        for window in windows {
            if move_float(&window, delta).is_some() {
                self.shifted.borrow_mut().push(Shift {
                    original: window,
                    delta,
                });
            }
        }
    }

    pub fn restore_reachable(&self, inset: i32) {
        let Some(output) = self.output.as_ref() else {
            return;
        };
        let left = output.usable["x"]
            .as_i64()
            .unwrap_or(i64::from(output.position.0))
            + i64::from(inset);
        let (reachable, waiting) = self.shifted.take().into_iter().partition(|saved| {
            let x = saved.original["x"].as_i64().unwrap_or_default();
            let width = saved.original["w"].as_i64().unwrap_or_default();
            x + width - (width / 4).clamp(10, 75) >= left
        });
        self.shifted.replace(waiting);
        Self::restore_windows(reachable);
    }

    pub fn restore(&self) {
        Self::restore_windows(self.shifted.take());
    }

    fn restore_windows(shifted: Vec<Shift>) {
        if shifted.is_empty() {
            return;
        }
        let windows = list("windows");
        for saved in shifted {
            let Some(window) = windows
                .iter()
                .find(|window| window["id"] == saved.original["id"])
            else {
                continue;
            };
            if window["x"].as_i64() == saved.original["x"].as_i64().map(|x| x + saved.delta)
                && [
                    "y",
                    "w",
                    "h",
                    "workspace",
                    "floating",
                    "fullscreen",
                    "maximized",
                    "region",
                ]
                .into_iter()
                .all(|key| window[key] == saved.original[key])
            {
                move_float(window, -saved.delta);
            }
        }
    }
}

fn absent(value: &Value) -> bool {
    value.is_null() || value == false || value == 0 || value == ""
}

fn move_float(window: &Value, delta: i64) -> Option<Value> {
    query(
        json!({ "action": "window-move-by", "window": &window["id"], "dx": delta, "dy": 0 }),
        "action",
    )
}

fn column_anchor(output: &Output) -> Option<(Value, Value)> {
    if output.workspace["layout"] != "scrolling" || output.workspace["window_count"].as_u64()? < 2 {
        return None;
    }
    let window = list("windows")
        .into_iter()
        .find(|window| window["id"] == output.workspace["focused_window"])?;
    if window["floating"] == true || window["fullscreen"] == true {
        return None;
    }
    let gap = if window["maximized_to_edges"] == true {
        0
    } else {
        query(json!({ "args": ["layout.gap"] }), "config-get")?["value"]
            .as_i64()
            .unwrap_or(0)
    };
    let width = output.usable["width"].as_i64()?;
    let settings = window["app_id"] == "local.nagara.Settings";
    let tolerance = if settings {
        ((width as f64 * 0.035).round() as i64).max(8)
    } else {
        8
    };
    let fits = (window["w"].as_i64()? - (width - 2 * gap)).abs() <= tolerance;
    let aligned = (window["x"].as_i64()? - (output.usable["x"].as_i64()? + gap)).abs() <= 8;
    (fits && (aligned || settings)).then(|| (output.workspace["id"].clone(), window["id"].clone()))
}

#[cfg(test)]
mod tests {
    use super::memory_usage;
    #[test]
    fn estimates_memory_with_available_pages() {
        assert_eq!(
            memory_usage("MemTotal: 8000 kB\nMemAvailable: 2000 kB\n"),
            Some(0.75)
        );
        assert_eq!(memory_usage("MemTotal: 0 kB\n"), None);
        assert_eq!(memory_usage("MemTotal: 8000 kB\n"), None);
    }
}
