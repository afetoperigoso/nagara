mod catalog;
mod history;
mod install;
mod launcher;
mod theme;

use gtk::prelude::*;
use gtk::{gio, glib};
use signal_hook::{
    consts::signal::{SIGINT, SIGTERM},
    flag,
};
use std::{
    env,
    ffi::OsStr,
    io,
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

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(program);
        command.env("NAGARA_COMMAND", self.root.join("nagara"));
        command
    }

    fn python(&self, script: impl AsRef<OsStr>) -> Command {
        let mut command = self.command("python3");
        command.arg(script);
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

fn supervise(paths: &Paths) -> Result<i32> {
    if !paths.bar().is_file() {
        return exec(&mut paths.command(paths.legacy().join("iniciar-shell")));
    }
    let stop = Arc::new(AtomicBool::new(false));
    flag::register(SIGTERM, Arc::clone(&stop))?;
    flag::register(SIGINT, Arc::clone(&stop))?;
    let mut children: Vec<Child> = Vec::new();
    let result = (|| -> Result<i32> {
        children.push(spawn(paths.command("awww-daemon").arg("--no-cache"))?);
        children.push(spawn(
            paths
                .command("wl-paste")
                .args(["--watch", "cliphist", "store"]),
        )?);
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
            paths
                .python(paths.root.join("tools/palette"))
                .arg("background"),
        )?);
        children.push(spawn(
            paths
                .python(paths.config.join("nagara-widgets/widget.py"))
                .arg("--restore"),
        )?);
        children.push(spawn(
            paths
                .command("waybar")
                .arg("-c")
                .arg(paths.bar())
                .arg("-s")
                .arg(paths.config.join("waybar/style.css")),
        )?);
        let bar = children.last_mut().expect("Waybar iniciada");
        while !stop.load(Ordering::Relaxed) {
            if let Some(status) = bar.try_wait()? {
                return Ok(status_code(status));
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
        "python3",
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
    for script in ["panel.py", "settings.py"] {
        if !paths.panel().join(script).is_file() {
            eprintln!("Componente ausente: {script}");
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
        "panel" | "settings" => exec(
            paths
                .python(paths.panel().join(format!("{action}.py")))
                .args(args),
        ),
        "notifications" | "clipboard" => history::run(&paths, action == "clipboard"),
        "widgets" => exec(
            paths
                .python(paths.config.join("nagara-widgets/widget.py"))
                .args(args),
        ),
        "theme" => {
            let legacy = paths.home.join(".local/bin/eos-theme");
            let tool = if !paths.bar().is_file() && legacy.is_file() {
                legacy
            } else {
                paths.root.join("tools/palette")
            };
            exec(paths.python(tool).args(args))
        }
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
