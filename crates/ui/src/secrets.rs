//! Storage for the external-service API tokens (`Kama-Home` and `Kama-Foundry`).
//!
//! On Linux, tokens live in the session Secret Service (`org.freedesktop.secrets`,
//! backed by `coquille-keyring`), never in plaintext `config.toml`. Any legacy
//! `[spatial].tasks_token` or `[spatial].foundry_token` still present in
//! `config.toml` is migrated once into the keyring and removed from the file
//! only after the keyring write succeeds.
//!
//! On Windows, `coquille-keyring` is not available and tokens currently remain
//! in `config.toml` (with redacted `Debug`) until Windows Credential Manager
//! support is wired and tested on Windows.

use std::fmt;
use std::path::PathBuf;

use zeroize::Zeroize;

/// Identifies one of the launcher's external-service API tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Token {
    /// Kama-Home (`Vie quotidienne` and `Agenda`).
    Tasks,
    /// Kama-Foundry (`Tâches des projets`).
    Foundry,
}

impl Token {
    /// Stable attribute value stored under the `service` key in the keyring.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub const fn service_name(self) -> &'static str {
        match self {
            Self::Tasks => "tasks",
            Self::Foundry => "foundry",
        }
    }

    /// Human-readable label shown for the item in Secret Service tools.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tasks => "Coquille — Kama-Home",
            Self::Foundry => "Coquille — Kama-Foundry",
        }
    }

    /// Key name under `[spatial]` in `config.toml` (legacy on Linux, active on Windows).
    pub const fn config_key(self) -> &'static str {
        match self {
            Self::Tasks => "tasks_token",
            Self::Foundry => "foundry_token",
        }
    }
}

/// Loaded external-service tokens, zeroized on drop and redacted from `Debug`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Tokens {
    pub tasks: Option<String>,
    pub foundry: Option<String>,
}

impl Tokens {
    /// Returns a cloned copy of the requested token, if set.
    pub fn get(&self, token: Token) -> Option<String> {
        match token {
            Token::Tasks => self.tasks.clone(),
            Token::Foundry => self.foundry.clone(),
        }
    }

    /// Returns a borrowed view of the requested token, if set.
    pub fn as_deref(&self, token: Token) -> Option<&str> {
        match token {
            Token::Tasks => self.tasks.as_deref(),
            Token::Foundry => self.foundry.as_deref(),
        }
    }

    /// Updates one token slot in place.
    pub fn set_slot(&mut self, token: Token, value: Option<String>) {
        match token {
            Token::Tasks => self.tasks = value,
            Token::Foundry => self.foundry = value,
        }
    }
}

impl Drop for Tokens {
    fn drop(&mut self) {
        if let Some(value) = &mut self.tasks {
            value.zeroize();
        }
        if let Some(value) = &mut self.foundry {
            value.zeroize();
        }
    }
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redact = |v: &Option<String>| {
            if v.is_some() {
                "Some(\"[redacted]\")"
            } else {
                "None"
            }
        };
        f.debug_struct("Tokens")
            .field("tasks", &format_args!("{}", redact(&self.tasks)))
            .field("foundry", &format_args!("{}", redact(&self.foundry)))
            .finish()
    }
}

/// Loads tokens from the platform secret store, migrating any legacy plaintext
/// tokens present in `config_path` one way on Linux.
///
/// If the keyring cannot be reached on Linux, any `legacy` token is returned in
/// memory and `config_path` is left untouched so nothing is lost.
pub async fn load_and_migrate(config_path: PathBuf, legacy: Tokens) -> Tokens {
    #[cfg(target_os = "linux")]
    {
        linux::load_and_migrate(config_path, legacy).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = config_path;
        legacy
    }
}

/// Stores or clears `token`. On Linux, fails explicitly when the keyring cannot
/// be reached rather than silently falling back to plaintext `config.toml`.
pub async fn set(config_path: PathBuf, token: Token, value: Option<String>) -> Result<(), String> {
    let cleaned = value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    #[cfg(target_os = "linux")]
    {
        linux::set(config_path, token, cleaned).await
    }
    #[cfg(not(target_os = "linux"))]
    {
        tokio::task::spawn_blocking(move || {
            let change = match token {
                Token::Tasks => coquille_config::Change::TasksToken(cleaned),
                Token::Foundry => coquille_config::Change::FoundryToken(cleaned),
            };
            coquille_config::update(&config_path, |text| coquille_config::apply(text, &change))
                .map_err(|error| format!("Clé non enregistrée : {error}"))
        })
        .await
        .unwrap_or_else(|error| Err(format!("Clé non enregistrée : {error}")))
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use tracing::{info, warn};
    use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
    use zbus::{Connection, Proxy};

    use super::{Token, Tokens};

    const BUS_NAME: &str = "org.freedesktop.secrets";
    const SERVICE_PATH: &str = "/org/freedesktop/secrets";
    const DEFAULT_ALIAS_PATH: &str = "/org/freedesktop/secrets/aliases/default";
    const SERVICE_IFACE: &str = "org.freedesktop.Secret.Service";
    const COLLECTION_IFACE: &str = "org.freedesktop.Secret.Collection";
    const ITEM_IFACE: &str = "org.freedesktop.Secret.Item";
    const SESSION_IFACE: &str = "org.freedesktop.Secret.Session";
    const ITEM_LABEL: &str = "org.freedesktop.Secret.Item.Label";
    const ITEM_ATTRIBUTES: &str = "org.freedesktop.Secret.Item.Attributes";
    const ITEM_TYPE: &str = "org.freedesktop.Secret.Item.Type";
    const SCHEMA: &str = "org.freedesktop.Secret.Generic";
    const CONTENT_TYPE: &str = "text/plain";

    type SecretStruct = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

    pub(super) fn attributes(token: Token) -> HashMap<String, String> {
        HashMap::from([
            ("application".to_owned(), "coquille".to_owned()),
            ("service".to_owned(), token.service_name().to_owned()),
        ])
    }

    async fn open_session(connection: &Connection) -> zbus::Result<OwnedObjectPath> {
        let service = Proxy::new(connection, BUS_NAME, SERVICE_PATH, SERVICE_IFACE).await?;
        let (_output, session): (OwnedValue, OwnedObjectPath) = service
            .call("OpenSession", &("plain", Value::from("")))
            .await?;
        Ok(session)
    }

    async fn close_session(connection: &Connection, session: &OwnedObjectPath) {
        if let Ok(proxy) = Proxy::new(connection, BUS_NAME, session.as_str(), SESSION_IFACE).await {
            let _ = proxy.call_noreply("Close", &()).await;
        }
    }

    async fn default_collection(connection: &Connection) -> zbus::Result<OwnedObjectPath> {
        let service = Proxy::new(connection, BUS_NAME, SERVICE_PATH, SERVICE_IFACE).await?;
        let alias: OwnedObjectPath = service.call("ReadAlias", &("default",)).await?;
        if alias.as_str() == "/" {
            OwnedObjectPath::try_from(DEFAULT_ALIAS_PATH).map_err(zbus::Error::from)
        } else {
            Ok(alias)
        }
    }

    async fn read_one(
        connection: &Connection,
        collection: &OwnedObjectPath,
        session: &OwnedObjectPath,
        token: Token,
    ) -> zbus::Result<Option<String>> {
        let col = Proxy::new(connection, BUS_NAME, collection.as_str(), COLLECTION_IFACE).await?;
        let items: Vec<OwnedObjectPath> = col.call("SearchItems", &(attributes(token),)).await?;
        let Some(item_path) = items.into_iter().next() else {
            return Ok(None);
        };
        let item = Proxy::new(connection, BUS_NAME, item_path.as_str(), ITEM_IFACE).await?;
        let secret: SecretStruct = item.call("GetSecret", &(session,)).await?;
        let text = String::from_utf8(secret.2)
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Ok(text)
    }

    async fn write_one(
        connection: &Connection,
        collection: &OwnedObjectPath,
        session: &OwnedObjectPath,
        token: Token,
        value: &str,
    ) -> zbus::Result<()> {
        let col = Proxy::new(connection, BUS_NAME, collection.as_str(), COLLECTION_IFACE).await?;
        let mut props: HashMap<String, OwnedValue> = HashMap::new();
        props.insert(
            ITEM_LABEL.to_owned(),
            OwnedValue::from(zbus::zvariant::Str::from(token.label())),
        );
        props.insert(
            ITEM_ATTRIBUTES.to_owned(),
            Value::from(attributes(token)).try_to_owned()?,
        );
        props.insert(
            ITEM_TYPE.to_owned(),
            OwnedValue::from(zbus::zvariant::Str::from(SCHEMA)),
        );
        let secret: SecretStruct = (
            session.clone(),
            Vec::new(),
            value.as_bytes().to_vec(),
            CONTENT_TYPE.to_owned(),
        );
        let _created: (OwnedObjectPath, OwnedObjectPath) =
            col.call("CreateItem", &(props, secret, true)).await?;
        Ok(())
    }

    async fn delete_one(
        connection: &Connection,
        collection: &OwnedObjectPath,
        token: Token,
    ) -> zbus::Result<()> {
        let col = Proxy::new(connection, BUS_NAME, collection.as_str(), COLLECTION_IFACE).await?;
        let items: Vec<OwnedObjectPath> = col.call("SearchItems", &(attributes(token),)).await?;
        for item_path in items {
            let item = Proxy::new(connection, BUS_NAME, item_path.as_str(), ITEM_IFACE).await?;
            let _prompt: OwnedObjectPath = item.call("Delete", &()).await?;
        }
        Ok(())
    }

    async fn strip_legacy(config_path: PathBuf, token: Token) {
        let key = token.config_key();
        let res = tokio::task::spawn_blocking(move || {
            coquille_config::update(&config_path, |text| {
                coquille_config::without(text, &["spatial", key])
            })
        })
        .await;
        match res {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                warn!(%error, key, "could not remove migrated token from config.toml")
            }
            Err(error) => warn!(%error, key, "failed to join config.toml token cleanup"),
        }
    }

    pub(super) async fn load_and_migrate(config_path: PathBuf, legacy: Tokens) -> Tokens {
        let connection = match Connection::session().await {
            Ok(conn) => conn,
            Err(error) => {
                warn!(%error, "cannot connect to session D-Bus for keyring; keeping legacy tokens");
                return legacy;
            }
        };
        let session = match open_session(&connection).await {
            Ok(session) => session,
            Err(error) => {
                warn!(%error, "cannot open keyring session; keeping legacy tokens");
                return legacy;
            }
        };
        let result = async {
            let collection = default_collection(&connection).await?;
            let mut resolved = Tokens::default();
            for token in [Token::Tasks, Token::Foundry] {
                let old = legacy.get(token);
                let stored = match read_one(&connection, &collection, &session, token).await {
                    Ok(stored) => stored,
                    Err(error) => {
                        warn!(%error, service = token.service_name(), "keyring read failed; keeping legacy token");
                        resolved.set_slot(token, old);
                        continue;
                    }
                };
                match (stored, old) {
                    (Some(current), Some(_)) => {
                        resolved.set_slot(token, Some(current));
                        strip_legacy(config_path.clone(), token).await;
                        info!(
                            service = token.service_name(),
                            "removed duplicate legacy spatial token from config.toml"
                        );
                    }
                    (Some(current), None) => {
                        resolved.set_slot(token, Some(current));
                    }
                    (None, Some(old_value)) => {
                        match write_one(&connection, &collection, &session, token, &old_value).await {
                            Ok(()) => {
                                strip_legacy(config_path.clone(), token).await;
                                info!(
                                    service = token.service_name(),
                                    "migrated spatial API token from config.toml to keyring"
                                );
                            }
                            Err(error) => {
                                warn!(%error, service = token.service_name(), "keyring migration write failed; keeping legacy token");
                            }
                        }
                        resolved.set_slot(token, Some(old_value));
                    }
                    (None, None) => {}
                }
            }
            Ok::<Tokens, zbus::Error>(resolved)
        }
        .await;
        close_session(&connection, &session).await;
        match result {
            Ok(tokens) => tokens,
            Err(error) => {
                warn!(%error, "keyring read/migration failed; keeping legacy tokens");
                legacy
            }
        }
    }

    pub(super) async fn set(
        config_path: PathBuf,
        token: Token,
        value: Option<String>,
    ) -> Result<(), String> {
        let connection = Connection::session()
            .await
            .map_err(|error| format!("Trousseau inaccessible (bus de session) : {error}"))?;
        let session = open_session(&connection)
            .await
            .map_err(|error| format!("Trousseau inaccessible : {error}"))?;
        let result = async {
            let collection = default_collection(&connection).await?;
            match value.as_deref() {
                Some(secret) => {
                    write_one(&connection, &collection, &session, token, secret).await?;
                }
                None => {
                    delete_one(&connection, &collection, token).await?;
                }
            }
            Ok::<(), zbus::Error>(())
        }
        .await;
        close_session(&connection, &session).await;
        match result {
            Ok(()) => {
                strip_legacy(config_path, token).await;
                Ok(())
            }
            Err(error) => Err(format!(
                "Impossible d'enregistrer la clé dans le trousseau : {error}"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_debug_is_redacted() {
        let tokens = Tokens {
            tasks: Some("kama_secret".to_owned()),
            foundry: Some("kma_secret".to_owned()),
        };
        let rendered = format!("{tokens:?}");
        assert!(!rendered.contains("kama_secret"));
        assert!(!rendered.contains("kma_secret"));
        assert!(rendered.contains("[redacted]"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn keyring_attributes_identify_coquille_service() {
        let attrs = linux::attributes(Token::Tasks);
        assert_eq!(
            attrs.get("application").map(String::as_str),
            Some("coquille")
        );
        assert_eq!(attrs.get("service").map(String::as_str), Some("tasks"));
        let attrs = linux::attributes(Token::Foundry);
        assert_eq!(attrs.get("service").map(String::as_str), Some("foundry"));
    }
}
