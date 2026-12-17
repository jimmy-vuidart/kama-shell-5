//! Turns the automatic login of greetd on or off: the only thing this
//! program does as root, started by `pkexec` from the settings screen.
//!
//! It trusts nothing it is given: the account must be a person of the
//! system and the session one of those installed; the command written is
//! the one of that session, never one passed on the command line.

use std::fs::OpenOptions;
use std::path::Path;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use coquille_login_core::autologin::{self, Autologin, GREETD_CONFIG};
use coquille_login_core::{account, sessions};

/// Règle la connexion automatique de l'écran de connexion (greetd).
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    action: Action,
}

#[derive(Debug, Subcommand)]
enum Action {
    /// Ouvre cette session de ce compte au démarrage, sans mot de passe.
    On {
        #[arg(long)]
        user: String,
        /// Nom du fichier de la session, sans `.desktop` (par exemple
        /// « coquille »).
        #[arg(long)]
        session: String,
    },
    /// Demande le mot de passe à chaque démarrage.
    Off,
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("coquille-login-config : {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), String> {
    let wanted = match cli.action {
        Action::On { user, session } => {
            let passwd = std::fs::read_to_string("/etc/passwd").map_err(|e| e.to_string())?;
            if !account::people(&passwd).iter().any(|a| a.user == user) {
                return Err(format!("« {user} » n'est pas un compte de personne"));
            }
            let installed = sessions::installed("fr");
            let Some(session) = installed.iter().find(|s| s.id == session) else {
                return Err(format!("la session « {session} » n'est pas installée"));
            };
            Some(Autologin {
                user,
                command: autologin::command(session),
            })
        }
        Action::Off => None,
    };
    let lock_path = format!("{GREETD_CONFIG}.lock");
    let lock_file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|e| format!("{lock_path} illisible : {e}"))?;
    lock_file
        .lock()
        .map_err(|e| format!("verrou {lock_path} impossible : {e}"))?;
    let text = std::fs::read_to_string(GREETD_CONFIG)
        .map_err(|e| format!("{GREETD_CONFIG} illisible : {e}"))?;
    let Some(changed) = autologin::write(&text, wanted.as_ref()) else {
        return Err(format!("{GREETD_CONFIG} n'est pas du TOML valide"));
    };
    if changed == text {
        return Ok(());
    }
    // Written next to the file, then moved over it: never half a file.
    coquille_config::write_atomic(Path::new(GREETD_CONFIG), changed.as_bytes(), 0o644, true)
        .map_err(|e| e.to_string())
}
