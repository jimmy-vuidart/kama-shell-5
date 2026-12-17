//! The protocol of greetd (`greetd_ipc`): JSON messages, each preceded by
//! its length as a native-endian `u32`, on the socket named by
//! `GREETD_SOCK`. The greeter asks, greetd answers each request once.

use std::fmt;
use std::ops::Deref;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use zeroize::Zeroizing;

/// A secret string (such as a PAM password) zeroized on drop and redacted from `Debug`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretText(Zeroizing<String>);

impl SecretText {
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl Deref for SecretText {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl From<Zeroizing<String>> for SecretText {
    fn from(value: Zeroizing<String>) -> Self {
        Self(value)
    }
}

impl From<String> for SecretText {
    fn from(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
}

impl From<&str> for SecretText {
    fn from(value: &str) -> Self {
        Self(Zeroizing::new(value.to_owned()))
    }
}

impl fmt::Debug for SecretText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"[redacted]\"")
    }
}

impl Serialize for SecretText {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for SecretText {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self::from)
    }
}

/// The variable that names the socket of greetd.
pub const SOCKET_ENV: &str = "GREETD_SOCK";

/// What the greeter asks greetd.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    /// Starts a PAM conversation for this account.
    CreateSession {
        username: String,
    },
    /// The answer to the last question of PAM; none for a message that
    /// only informs.
    PostAuthMessageResponse {
        response: Option<SecretText>,
    },
    /// Once authenticated: the session to start when the greeter exits.
    StartSession {
        cmd: Vec<String>,
        env: Vec<String>,
    },
    CancelSession,
}

impl std::fmt::Debug for Request {
    // The answer to PAM is a password: never in a log.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CreateSession { username } => write!(formatter, "CreateSession({username})"),
            Self::PostAuthMessageResponse { response } => write!(
                formatter,
                "PostAuthMessageResponse({})",
                if response.is_some() { "…" } else { "none" }
            ),
            Self::StartSession { cmd, env } => write!(formatter, "StartSession({cmd:?}, {env:?})"),
            Self::CancelSession => formatter.write_str("CancelSession"),
        }
    }
}

/// What greetd answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Success,
    Error {
        error_type: ErrorType,
        description: String,
    },
    AuthMessage {
        auth_message_type: AuthMessageType,
        auth_message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorType {
    /// Authentication refused: the wrong password, a locked account.
    AuthError,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthMessageType {
    /// A question whose answer may show.
    Visible,
    /// A question whose answer stays hidden: the password.
    Secret,
    Info,
    Error,
}

/// Writes one message.
pub async fn write<T: Serialize>(
    stream: &mut (impl AsyncWrite + Unpin),
    message: &T,
) -> std::io::Result<()> {
    let body = zeroize::Zeroizing::new(serde_json::to_vec(message)?);
    let length = u32::try_from(body.len()).map_err(std::io::Error::other)?;
    stream.write_all(&length.to_ne_bytes()).await?;
    stream.write_all(&body).await?;
    stream.flush().await
}

/// Reads one message.
pub async fn read<T: for<'de> Deserialize<'de>>(
    stream: &mut (impl AsyncRead + Unpin),
) -> std::io::Result<T> {
    /// More than greetd ever sends: a broken length is not believed.
    const MAX: usize = 1 << 20;
    let mut length = [0; 4];
    stream.read_exact(&mut length).await?;
    let length = u32::from_ne_bytes(length) as usize;
    if length > MAX {
        return Err(std::io::Error::other("message too long"));
    }
    let mut body = zeroize::Zeroizing::new(vec![0; length]);
    stream.read_exact(&mut body).await?;
    Ok(serde_json::from_slice(&body)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_are_written_as_greetd_reads_them() {
        let json = |request: &Request| serde_json::to_string(request).unwrap();
        assert_eq!(
            json(&Request::CreateSession {
                username: "jimmy".into()
            }),
            r#"{"type":"create_session","username":"jimmy"}"#
        );
        assert_eq!(
            json(&Request::PostAuthMessageResponse { response: None }),
            r#"{"type":"post_auth_message_response","response":null}"#
        );
        assert_eq!(
            json(&Request::StartSession {
                cmd: vec!["coquille-session".into()],
                env: vec!["XDG_SESSION_TYPE=wayland".into()],
            }),
            r#"{"type":"start_session","cmd":["coquille-session"],"env":["XDG_SESSION_TYPE=wayland"]}"#
        );
        assert_eq!(
            json(&Request::CancelSession),
            r#"{"type":"cancel_session"}"#
        );
    }

    #[test]
    fn responses_of_greetd_are_read() {
        let read = |text: &str| serde_json::from_str::<Response>(text).unwrap();
        assert_eq!(read(r#"{"type":"success"}"#), Response::Success);
        assert_eq!(
            read(
                r#"{"type":"auth_message","auth_message_type":"secret","auth_message":"Password: "}"#
            ),
            Response::AuthMessage {
                auth_message_type: AuthMessageType::Secret,
                auth_message: "Password: ".into()
            }
        );
        assert_eq!(
            read(
                r#"{"type":"error","error_type":"auth_error","description":"pam_authenticate: AUTH_ERR"}"#
            ),
            Response::Error {
                error_type: ErrorType::AuthError,
                description: "pam_authenticate: AUTH_ERR".into()
            }
        );
    }

    #[test]
    fn the_password_never_shows_in_a_log() {
        let request = Request::PostAuthMessageResponse {
            response: Some("secret".into()),
        };
        assert!(!format!("{request:?}").contains("secret"));
    }

    #[tokio::test]
    async fn a_message_goes_through_with_its_length() {
        let (mut a, mut b) = tokio::io::duplex(256);
        write(&mut a, &Request::CancelSession).await.unwrap();
        let request: Request = read(&mut b).await.unwrap();
        assert_eq!(request, Request::CancelSession);
    }
}
