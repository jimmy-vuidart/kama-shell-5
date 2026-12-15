//! The link to greetd: requests go out, answers come back, one at a time.
//! In demo mode, a made-up greetd answers instead (password « coquille »;
//! the account locks after three failures), for trials and screenshots.

use std::path::PathBuf;

use iced::Subscription;
use iced::futures::{SinkExt, Stream};
use tokio::net::UnixStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tracing::{error, info};

use coquille_login::greetd::{self, AuthMessageType, ErrorType, Request, Response};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Mode {
    /// greetd, on its socket.
    Real(PathBuf),
    Demo,
}

/// What the login screen hears.
#[derive(Debug, Clone)]
pub enum Update {
    /// Requests go through this.
    Ready(UnboundedSender<Request>),
    Answer(Response),
    /// greetd hung up.
    Lost,
}

pub fn subscription(mode: Mode) -> Subscription<Update> {
    Subscription::run_with(mode, |mode| run(mode.clone()))
}

fn run(mode: Mode) -> impl Stream<Item = Update> {
    iced::stream::channel(8, async move |mut output| {
        let (requests, mut asked) = unbounded_channel();
        let _ = output.send(Update::Ready(requests)).await;
        let result = match mode {
            Mode::Real(path) => real(&path, &mut asked, &mut output).await,
            Mode::Demo => {
                demo(&mut asked, &mut output).await;
                Ok(())
            }
        };
        if let Err(error) = result {
            error!(%error, "greetd cannot be reached");
        }
        let _ = output.send(Update::Lost).await;
        std::future::pending::<()>().await;
    })
}

type Output = iced::futures::channel::mpsc::Sender<Update>;

async fn real(
    path: &std::path::Path,
    asked: &mut UnboundedReceiver<Request>,
    output: &mut Output,
) -> std::io::Result<()> {
    let mut stream = UnixStream::connect(path).await?;
    info!(path = %path.display(), "connected to greetd");
    while let Some(request) = asked.recv().await {
        info!(?request, "to greetd");
        greetd::write(&mut stream, &request).await?;
        let response: Response = greetd::read(&mut stream).await?;
        if !matches!(response, Response::AuthMessage { .. }) {
            info!(?response, "from greetd");
        }
        let _ = output.send(Update::Answer(response)).await;
    }
    Ok(())
}

/// A greetd of its own: what PAM would say, in the same order.
async fn demo(asked: &mut UnboundedReceiver<Request>, output: &mut Output) {
    const LOCKED_AFTER: u32 = 3;
    let mut failures = 0;
    let mut pending: Vec<Response> = Vec::new();
    while let Some(request) = asked.recv().await {
        // Checking a password takes a moment.
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        let message = |kind, text: &str| Response::AuthMessage {
            auth_message_type: kind,
            auth_message: text.to_owned(),
        };
        let response = match request {
            Request::CreateSession { .. } => {
                pending.clear();
                if failures >= LOCKED_AFTER {
                    pending.push(message(AuthMessageType::Info, "(9 minutes left to unlock)"));
                    pending.push(message(AuthMessageType::Secret, "Password: "));
                    message(
                        AuthMessageType::Error,
                        "The account is locked due to 3 failed logins.",
                    )
                } else {
                    message(AuthMessageType::Secret, "Password: ")
                }
            }
            Request::PostAuthMessageResponse { response } => match pending.pop() {
                Some(next) => next,
                None if failures < LOCKED_AFTER && response.as_deref() == Some("coquille") => {
                    Response::Success
                }
                None => {
                    failures += 1;
                    Response::Error {
                        error_type: ErrorType::AuthError,
                        description: "pam_authenticate: AUTH_ERR".to_owned(),
                    }
                }
            },
            Request::StartSession { cmd, .. } => {
                info!(?cmd, "demo: the session would start");
                Response::Success
            }
            Request::CancelSession => Response::Success,
        };
        let _ = output.send(Update::Answer(response)).await;
    }
}
