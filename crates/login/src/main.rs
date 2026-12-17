//! coquille-login: the login screen of coquille, a greeter of greetd.
//!
//! greetd starts `coquille --greeter`, which starts this program on the
//! screens; it asks for the password, then has greetd start the chosen
//! session, and leaves. The compositor leaves with it, so that the session
//! takes the screens as they are.

mod app;
mod service;
mod view;

use std::path::PathBuf;

use clap::Parser;
use coquille_ui::{shine, style};
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};

use crate::app::{Login, Options};
use crate::service::Mode;

/// L'écran de connexion de coquille (greeter de greetd).
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Sans greetd : un faux service répond. Le bon mot de passe est
    /// « coquille » ; le compte se bloque après trois échecs.
    #[arg(long)]
    demo: bool,

    /// Dossier de l'écran de connexion (apparence de la session, dernière
    /// session choisie).
    #[arg(long, value_name = "DOSSIER", default_value = coquille_config::login::LOGIN_DIR)]
    root: PathBuf,
}

fn main() -> iced_layershell::Result {
    let cli = Cli::parse();
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(
            "warn,wgpu_hal=error,usvg=error,svgtree=error,layershellev=error,coquille_login=info",
        )
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    let mode = match (
        cli.demo,
        std::env::var_os(coquille_login::greetd::SOCKET_ENV),
    ) {
        (false, Some(socket)) => Mode::Real(PathBuf::from(socket)),
        (false, None) => {
            tracing::error!("GREETD_SOCK is not set: greetd did not start this program (--demo?)");
            std::process::exit(2);
        }
        (true, _) => Mode::Demo,
    };
    let options = Options {
        mode,
        root: cli.root,
    };
    let (_, appearance) = app::load_initial_appearance(&options.root);
    if let Some(appearance) = &appearance {
        style::set_font(appearance.font());
    }
    shine::set_motion(
        appearance
            .as_ref()
            .is_none_or(coquille_config::Settings::animations),
    );

    iced_layershell::daemon(
        move || Login::new(options.clone()),
        || "coquille-login".to_owned(),
        Login::update,
        Login::view,
    )
    .style(Login::style)
    .subscription(Login::subscription)
    .settings(Settings {
        layer_settings: LayerShellSettings {
            start_mode: StartMode::Background,
            ..LayerShellSettings::default()
        },
        default_font: style::regular(),
        antialiasing: true,
        ..Settings::default()
    })
    .run()
}
