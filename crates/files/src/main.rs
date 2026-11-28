//! File manager and XDG `FileChooser` portal for the coquille shell.
//!
//! - Normal mode: `coquille-files [PATH]` opens the Nautilus-inspired file
//!   manager with Windows/Dolphin-style grouping.
//! - Portal daemon mode: `coquille-files --portal [--until PID]` serves
//!   `org.freedesktop.impl.portal.FileChooser` on the session D-Bus.
//! - Picker UI mode: `coquille-files --pick-request REQ --pick-response RES`
//!   opens the modal file chooser window spawned by the portal daemon.

mod app;
mod backend;
mod model;
mod view;

use std::path::PathBuf;

use clap::Parser;
use coquille_ui::style;
use iced::window;

use crate::app::{App, LaunchOptions};
use crate::model::picker::{PickerRequest, PickerResponse};

/// Wayland `app_id` matching `coquille-files.desktop` and the compositor's
/// `glassy` blur allowlist.
const APP_ID: &str = "coquille-files";

/// Gestionnaire de fichiers et sélecteur de fichiers système de coquille.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Dossier initial à ouvrir.
    path: Option<PathBuf>,

    /// Lancer le service D-Bus du portail XDG FileChooser.
    #[arg(long)]
    portal: bool,

    /// S'arrêter lorsque ce PID se termine (utilisé avec --portal).
    #[arg(long, value_name = "PID")]
    until: Option<u32>,

    /// Fichier JSON décrivant une requête de sélecteur de fichiers (usage interne portail).
    #[arg(long, hide = true)]
    pick_request: Option<PathBuf>,

    /// Fichier JSON où écrire la réponse du sélecteur de fichiers (usage interne portail).
    #[arg(long, hide = true)]
    pick_response: Option<PathBuf>,

    /// Fichier de configuration coquille (défaut : ~/.config/coquille/config.toml).
    #[arg(long, value_name = "FICHIER")]
    config: Option<PathBuf>,
}

fn main() -> iced::Result {
    let cli = Cli::parse();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(
            "warn,wgpu_hal=error,usvg=error,svgtree=error,coquille_files=info",
        )
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();

    if cli.portal {
        if let Err(err) = backend::portal::run_portal_daemon(cli.until) {
            tracing::error!(%err, "portal daemon exited with error");
            std::process::exit(1);
        }
        return Ok(());
    }

    let picker = match (&cli.pick_request, &cli.pick_response) {
        (Some(req_path), Some(res_path)) => {
            let req = std::fs::read_to_string(req_path)
                .ok()
                .and_then(|s| serde_json::from_str::<PickerRequest>(&s).ok());
            req.map(|request| (request, res_path.clone()))
        }
        _ => None,
    };

    let window_title = picker
        .as_ref()
        .map(|(req, _)| req.title.clone())
        .unwrap_or_else(|| "Fichiers".to_owned());

    let initial_size = if picker.is_some() {
        iced::Size::new(960.0, 640.0)
    } else {
        iced::Size::new(1120.0, 700.0)
    };

    let options = LaunchOptions {
        initial_path: cli.path,
        config_path: cli
            .config
            .or_else(coquille_config::default_path)
            .unwrap_or_else(|| PathBuf::from("config.toml")),
        picker,
    };

    let response_fallback = options
        .picker
        .as_ref()
        .map(|(_, res_path)| res_path.clone());

    let mut application =
        iced::application(move || App::new(options.clone()), App::update, App::view)
            .title(move |app: &App| app.window_title(&window_title))
            .subscription(App::subscription)
            .style(App::style)
            .theme(App::iced_theme)
            .default_font(style::REGULAR)
            .antialiasing(true)
            .window(window::Settings {
                size: initial_size,
                min_size: Some(iced::Size::new(720.0, 480.0)),
                decorations: false,
                transparent: true,
                platform_specific: window::settings::PlatformSpecific {
                    application_id: APP_ID.to_owned(),
                    ..Default::default()
                },
                ..window::Settings::default()
            });
    for font in style::FIGTREE {
        application = application.font(*font);
    }

    let result = application.run();
    // If closed via window button without explicit confirmation, write a cancelled response.
    if let Some(res_path) = response_fallback
        && !res_path.exists()
        && let Ok(json) = serde_json::to_string(&PickerResponse::cancelled())
    {
        let _ = std::fs::write(res_path, json);
    }
    result
}
