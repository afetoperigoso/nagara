mod catalog;
mod gallery;
mod history;
mod install;
mod launcher;
mod palette;
mod panel;
mod settings;
mod theme;
mod widgets;

use gtk::prelude::*;
use gtk::{gio, glib};
use signal_hook::{
    consts::signal::{SIGINT, SIGTERM},
    flag,
};
use std::{
    env,
    ffi::OsStr,
    fs,
    io::{self, Write},
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, ExitCode, ExitStatus},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const TRANSIENTS: [(&str, &str); 4] = [
    ("launcher", "local.nagara.Launcher"),
    ("panel", "local.nagara.Dashboard"),
    ("notifications", "local.nagara.Notifications"),
    ("clipboard", "local.nagara.Clipboard"),
];

struct Paths {
    root: PathBuf,
    home: PathBuf,
    config: PathBuf,
    state: PathBuf,
}

fn xdg(key: &str, fallback: PathBuf) -> PathBuf {
    env::var_os(key)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or(fallback)
}

impl Paths {
    fn detect() -> Result<Self> {
        let home = PathBuf::from(env::var_os("HOME").ok_or("HOME indisponível")?);
        let executable = env::current_exe()?;
        let root = executable
            .ancestors()
            .find(|directory| directory.join("payload/nagara-panel").is_dir())
            .ok_or("Não foi possível localizar os arquivos do Nagara")?
            .to_owned();
        Ok(Self {
            config: xdg("XDG_CONFIG_HOME", home.join(".config")),
            state: xdg("XDG_STATE_HOME", home.join(".local/state")),
            root,
            home,
        })
    }

    fn bar(&self) -> PathBuf {
        self.config.join("waybar/nagara.json")
    }
    fn legacy(&self) -> PathBuf {
        self.home.join("Work/umbriel-nagara")
    }
    fn panel(&self) -> PathBuf {
        self.config.join("nagara-panel")
    }

    fn cli(&self) -> PathBuf {
        if self.root == std::path::Path::new("/usr/share/nagara") {
            PathBuf::from("/usr/bin/nagara")
        } else {
            self.root.join("nagara")
        }
    }

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command.env("NAGARA_COMMAND", self.cli());
        command
    }
}

fn register_dismiss(app: &gtk::Application) {
    let dismiss = gio::SimpleAction::new("dismiss", None);
    let weak_app = app.downgrade();
    dismiss.connect_activate(move |_, _| {
        if let Some(app) = weak_app.upgrade() {
            for window in app.windows() {
                window.close();
            }
        }
    });
    app.add_action(&dismiss);
}

fn dismiss_others(action: &str) {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return;
    };
    let parameters = (
        "dismiss",
        Vec::<glib::Variant>::new(),
        std::collections::HashMap::<String, glib::Variant>::new(),
    )
        .to_variant();
    for (component, app_id) in TRANSIENTS {
        if component == action {
            continue;
        }
        let path = format!("/{}", app_id.replace('.', "/"));
        let _ = bus.call_sync(
            Some(app_id),
            &path,
            "org.gtk.Actions",
            "Activate",
            Some(&parameters),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            1000,
            gio::Cancellable::NONE,
        );
    }
}

fn exec(command: &mut Command) -> Result<i32> {
    let error = command.exec();
    Err(format!("{:?}: {error}", command.get_program()).into())
}

fn spawn(command: &mut Command) -> io::Result<Child> {
    command.spawn().map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("{:?}: {error}", command.get_program()),
        )
    })
}

fn legacy_bar_contents(paths: &Paths) -> Result<String> {
    let source = paths.legacy().join("bar.json");
    let mut config = serde_json::from_slice::<serde_json::Value>(&fs::read(&source)?)?;
    if !config.is_object() {
        return Err(format!("Perfil Waybar inválido: {}", source.display()).into());
    }
    let cli = glib::shell_quote(paths.cli())
        .to_string_lossy()
        .into_owned();
    for (section, action) in [
        ("clock", "panel"),
        ("custom/painel", "panel"),
        ("custom/notificacoes", "notifications"),
        ("custom/galeria", "theme wallpaper"),
    ] {
        if let Some(section) = config
            .get_mut(section)
            .and_then(serde_json::Value::as_object_mut)
        {
            section.insert("on-click".into(), format!("{cli} {action}").into());
        }
    }
    for (section, library) in [
        ("cffi/borda", "borda.so.1"),
        ("cffi/minimizadas", "minimizadas.so.2"),
    ] {
        if let Some(section) = config
            .get_mut(section)
            .and_then(serde_json::Value::as_object_mut)
        {
            let library = paths.root.join("build").join(library);
            section.insert(
                "module_path".into(),
                library.to_string_lossy().into_owned().into(),
            );
        }
    }
    Ok(serde_json::to_string_pretty(&config)?)
}

fn legacy_bar(paths: &Paths) -> Result<tempfile::NamedTempFile> {
    let runtime = xdg("XDG_RUNTIME_DIR", env::temp_dir());
    let mut profile = tempfile::Builder::new()
        .prefix("nagara-waybar-")
        .suffix(".json")
        .tempfile_in(runtime)?;
    profile.write_all(legacy_bar_contents(paths)?.as_bytes())?;
    profile.flush()?;
    Ok(profile)
}

fn bar_revision(paths: &Paths) -> Option<(u64, std::time::SystemTime)> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(paths.legacy().join("bar.json")).ok()?;
    Some((meta.ino(), meta.modified().ok()?))
}

fn active_user_unit(paths: &Paths, unit: &str) -> bool {
    paths
        .command("systemctl")
        .args(["--user", "is-active", "--quiet", unit])
        .status()
        .is_ok_and(|status| status.success())
}

fn supervise(paths: &Paths) -> Result<i32> {
    let legacy = (!paths.bar().is_file())
        .then(|| legacy_bar(paths))
        .transpose()?;
    let bar_config = legacy
        .as_ref()
        .map(|profile| profile.path().to_owned())
        .unwrap_or_else(|| paths.bar());
    let stop = Arc::new(AtomicBool::new(false));
    flag::register(SIGTERM, Arc::clone(&stop))?;
    flag::register(SIGINT, Arc::clone(&stop))?;
    let mut children: Vec<Child> = Vec::new();
    let result = (|| -> Result<i32> {
        if !active_user_unit(paths, "nagara-wallpaper.service") {
            children.push(spawn(paths.command("awww-daemon").arg("--no-cache"))?);
        }
        if !active_user_unit(paths, "nagara-clipboard.service") {
            children.push(spawn(
                paths
                    .command("wl-paste")
                    .args(["--watch", "cliphist", "store"]),
            )?);
        }
        let _ = paths
            .command("systemctl")
            .args([
                "--user",
                "import-environment",
                "WAYLAND_DISPLAY",
                "XDG_CONFIG_HOME",
            ])
            .env("XDG_CONFIG_HOME", &paths.config)
            .status()?;
        let _ = paths
            .command("systemctl")
            .args(["--user", "start", "--no-block", "mako.service"])
            .status()?;
        children.push(spawn(
            paths.command(paths.cli()).args(["theme", "background"]),
        )?);
        children.push(spawn(
            paths.command(paths.cli()).args(["widgets", "--restore"]),
        )?);
        let mut bar = paths.command("waybar");
        bar.arg("-c")
            .arg(&bar_config)
            .arg("-s")
            .arg(paths.config.join("waybar/style.css"));
        if legacy.is_some() && paths.config.join("waybar/locale").is_dir() {
            let locale = paths.config.join("waybar/locale");
            let mut locations = vec![locale];
            if let Some(previous) = env::var_os("LOCPATH") {
                locations.extend(env::split_paths(&previous));
            }
            bar.env("LOCPATH", env::join_paths(locations)?)
                .env("LC_ALL", "pt_BR.UTF-8");
        }
        children.push(spawn(&mut bar)?);
        let bar = children.last_mut().expect("Waybar iniciada");
        let mut revision = bar_revision(paths);
        let mut next_check = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            if let Some(status) = bar.try_wait()? {
                return Ok(status_code(status));
            }
            if legacy.is_some() && Instant::now() >= next_check {
                let updated = bar_revision(paths);
                if updated.is_some() && updated != revision {
                    revision = updated;
                    match legacy_bar_contents(paths)
                        .and_then(|data| install::write_text_if_changed(&bar_config, &data))
                    {
                        Ok(true) => {
                            // This is the unreaped Waybar child owned by the session.
                            unsafe {
                                libc::kill(bar.id() as libc::pid_t, libc::SIGUSR2);
                            }
                        }
                        Ok(false) => (),
                        Err(error) => eprintln!("Nagara Waybar: {error}"),
                    }
                }
                next_check = Instant::now() + Duration::from_millis(400);
            }
            thread::sleep(Duration::from_millis(80));
        }
        Ok(0)
    })();

    for child in &mut children {
        if matches!(child.try_wait(), Ok(None)) {
            // A child that has not been reaped retains ownership of its PID.
            unsafe {
                libc::kill(child.id() as libc::pid_t, SIGTERM);
            }
        }
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    for child in &mut children {
        while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
        }
        if matches!(child.try_wait(), Ok(None)) {
            let _ = child.kill();
        }
        let _ = child.wait();
    }
    result
}

fn status_code(status: ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(1))
}

fn doctor(paths: &Paths) -> i32 {
    let dependencies = [
        "umbriel",
        "waybar",
        "mako",
        "notify-send",
        "awww",
        "awww-daemon",
        "wl-paste",
        "cliphist",
        "wpctl",
        "systemctl",
    ];
    let missing: Vec<_> = dependencies
        .into_iter()
        .filter(|name| glib::find_program_in_path(name).is_none())
        .collect();
    let profile = if paths.bar().is_file() {
        paths.bar()
    } else {
        paths.legacy().join("bar.json")
    };
    println!("Perfil Waybar: {}", profile.display());
    if !missing.is_empty() {
        eprintln!("Dependências ausentes: {}", missing.join(", "));
    }
    if !profile.is_file() {
        eprintln!("Instale o perfil com nagara install.");
    }
    let mut healthy = missing.is_empty() && profile.is_file();
    for asset in [
        "style.css",
        "settings.css",
        "launcher.css",
        "history.css",
        "controls.css",
        "gallery.css",
    ] {
        if !paths.panel().join(asset).is_file() {
            eprintln!("Componente ausente: {asset}");
            healthy = false;
        }
    }
    i32::from(!healthy)
}

fn usage() {
    println!(
        "Nagara {}\nUso: nagara <panel|launcher|settings|notifications|clipboard|widgets|theme|install|adopt|doctor|session|start> [argumentos]",
        env!("CARGO_PKG_VERSION")
    );
}

fn run() -> Result<i32> {
    let mut args = env::args_os().skip(1);
    let action = args.next().unwrap_or_default();
    let action = action.to_str().ok_or("Comando inválido")?;
    match action {
        "-h" | "--help" => {
            usage();
            return Ok(0);
        }
        "-V" | "--version" => {
            println!("nagara {}", env!("CARGO_PKG_VERSION"));
            return Ok(0);
        }
        "" => {
            usage();
            return Ok(2);
        }
        _ => (),
    }
    let paths = Paths::detect()?;
    if matches!(
        action,
        "panel" | "launcher" | "settings" | "notifications" | "clipboard"
    ) {
        dismiss_others(action);
    }
    match action {
        "launcher" => launcher::run(&paths),
        "panel" => panel::run(&paths),
        "settings" => {
            let initial = args.next();
            settings::run(&paths, initial.as_deref().and_then(OsStr::to_str))
        }
        "notifications" | "clipboard" => history::run(&paths, action == "clipboard"),
        "widgets" => widgets::run(&paths, &args.collect::<Vec<_>>()),
        "theme" => palette::run(&paths, &args.collect::<Vec<_>>()),
        "install" | "adopt" => match args.next().as_deref() {
            None => install::run(&paths, action == "adopt"),
            Some(arg) if arg == "--help" || arg == "-h" => {
                println!("Uso: nagara {action}");
                Ok(0)
            }
            _ => Err(format!("Uso: nagara {action}").into()),
        },
        "doctor" => Ok(doctor(&paths)),
        "session" => supervise(&paths),
        "start" => exec(
            paths
                .command("umbriel")
                .arg("-c")
                .arg(paths.config.join("umbriel/config.toml"))
                .args(args),
        ),
        _ => {
            eprintln!("Comando desconhecido: {action}");
            usage();
            Ok(2)
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code as u8),
        Err(error) => {
            eprintln!("Nagara: {error}");
            ExitCode::FAILURE
        }
    }
}
