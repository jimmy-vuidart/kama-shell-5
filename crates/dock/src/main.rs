//! The dock of the coquille shell: a side bar on each screen, the launcher,
//! the notifications, the control center and its mixer.

mod app;
mod backend;
mod config;
mod model;
mod steam;
mod surfaces;
mod ui;

use std::path::PathBuf;

use clap::Parser;

use crate::app::{Dock, Options};
use crate::backend::Backend;

/// Le dock de coquille : barre latérale de chaque écran, lanceur,
/// notifications, centre de contrôle.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Simule tout : fenêtres, son, réseau, Bluetooth, luminosité, session.
    /// Rien n'est lu ni modifié sur le système.
    #[arg(long)]
    mock: bool,

    /// Les services réels à utiliser, séparés par des virgules ; les autres
    /// sont simulés. Sans cette option : tous.
    #[arg(long, value_enum, value_delimiter = ',', value_name = "SERVICES")]
    backends: Option<Vec<Backend>>,

    /// L'écran où s'afficher, par son nom ; par défaut l'écran gauche que
    /// désigne le compositeur.
    #[arg(long, value_name = "NOM")]
    output: Option<String>,

    /// Fichier de configuration (défaut : ~/.config/coquille/config.toml).
    #[arg(long, value_name = "FICHIER")]
    config: Option<PathBuf>,

    /// Dossier où garder les volumes par application
    /// (défaut : ~/.local/state/coquille).
    #[arg(long, value_name = "DOSSIER")]
    state_dir: Option<PathBuf>,

    /// Ouvre le lanceur dès le démarrage.
    #[arg(long)]
    launcher: bool,

    /// Ouvre le centre de contrôle et son mixeur dès le démarrage.
    #[arg(long)]
    mixer: bool,
}

fn state_dir() -> PathBuf {
    coquille_config::paths::state_dir().unwrap_or_else(|| PathBuf::from("coquille-state"))
}

fn build_options(cli: Cli) -> Options {
    // Simulated, the dock writes nowhere the real one would: its state goes
    // to a directory of its own.
    let real = match (cli.backends, cli.mock) {
        (Some(backends), _) => backends,
        (None, true) => Vec::new(),
        (None, false) => Backend::DEFAULT.to_vec(),
    };
    let scratch = || std::env::temp_dir().join("coquille-dock-mock");
    Options {
        real,
        output: cli.output,
        config: cli
            .config
            .or_else(config::default_path)
            .unwrap_or_else(|| PathBuf::from("config.toml")),
        state_dir: cli
            .state_dir
            .unwrap_or_else(|| if cli.mock { scratch() } else { state_dir() }),
        launcher: cli.launcher,
        mixer: cli.mixer,
    }
}

#[cfg(target_os = "linux")]
fn main() -> iced_layershell::Result {
    use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};

    let cli = Cli::parse();
    init_logging();
    let options = build_options(cli);
    if let Some(path) = coquille_config::default_path() {
        ui::style::set_font(coquille_config::read_font(&path));
    }
    iced_layershell::daemon(
        move || Dock::new(options.clone()),
        || "coquille-dock".to_owned(),
        Dock::update,
        Dock::view,
    )
    .style(Dock::style)
    .subscription(Dock::subscription)
    .settings(Settings {
        layer_settings: LayerShellSettings {
            // No surface at first: the bar opens once its screen is known.
            start_mode: StartMode::Background,
            ..LayerShellSettings::default()
        },
        default_font: ui::style::regular(),
        antialiasing: true,
        ..Settings::default()
    })
    .run()
}

#[cfg(not(target_os = "linux"))]
fn main() -> iced::Result {
    let cli = Cli::parse();
    init_logging();
    let options = build_options(cli);
    if let Some(path) = coquille_config::default_path() {
        ui::style::set_font(coquille_config::read_font(&path));
    }
    let mut daemon = iced::daemon(move || Dock::new(options.clone()), Dock::update, Dock::view)
        .title(|_state: &Dock, _id| String::new())
        .style(Dock::style)
        .subscription(Dock::subscription)
        .default_font(ui::style::regular())
        .antialiasing(true);
    let result = daemon.run();
    surfaces::cleanup_all();
    result
}

fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(
            "warn,wgpu_hal=error,usvg=error,svgtree=error,layershellev=error,coquille_dock=info",
        )
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}
