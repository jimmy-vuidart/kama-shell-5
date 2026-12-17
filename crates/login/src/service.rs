//! The link to greetd: requests go out, answers come back, one at a time.
//! In demo mode, a made-up greetd answers instead (password « coquille »;
//! the account locks after three failures), for trials and screenshots.

use std::path::PathBuf;
use std::time::Duration;

use iced::Subscription;
use iced::futures::{SinkExt, Stream};
use tokio::net::UnixStream;
use tokio::signal::unix::{Signal, SignalKind, signal};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tracing::{error, info, warn};

use coquille_login::greetd::{self, AuthMessageType, ErrorType, Request, Response};

/// Short cap when sending `CancelSession` on `SIGTERM` before exit.
const CANCEL_TIMEOUT: Duration = Duration::from_millis(500);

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
    /// `SIGTERM` received; any active session was cancelled and the greeter should exit.
    Shutdown,
}

pub fn subscription(mode: Mode) -> Subscription<Update> {
    Subscription::run_with(mode, |mode| run(mode.clone()))
}

enum StopReason {
    Lost,
    Shutdown,
}

async fn recv_sigterm(sig: &mut Option<Signal>) {
    match sig {
        Some(sig) => {
            if sig.recv().await.is_none() {
                std::future::pending::<()>().await;
            }
        }
        None => std::future::pending::<()>().await,
    }
}

fn run(mode: Mode) -> impl Stream<Item = Update> {
    iced::stream::channel(8, async move |mut output| {
        let (requests, mut asked) = unbounded_channel();
        let _ = output.send(Update::Ready(requests)).await;
        let mut sigterm = match signal(SignalKind::terminate()) {
            Ok(sig) => Some(sig),
            Err(error) => {
                warn!(%error, "cannot install SIGTERM handler");
                None
            }
        };
        let result = match mode {
            Mode::Real(path) => real(&path, &mut asked, &mut output, &mut sigterm).await,
            Mode::Demo => Ok(demo(&mut asked, &mut output, &mut sigterm).await),
        };
        match result {
            Ok(StopReason::Shutdown) => {
                let _ = output.send(Update::Shutdown).await;
            }
            Ok(StopReason::Lost) => {
                let _ = output.send(Update::Lost).await;
            }
            Err(error) => {
                error!(%error, "greetd cannot be reached");
                let _ = output.send(Update::Lost).await;
            }
        }
        std::future::pending::<()>().await;
    })
}

type Output = iced::futures::channel::mpsc::Sender<Update>;

async fn cancel_on_shutdown(stream: &mut UnixStream) {
    info!("SIGTERM received: cancelling active greetd session");
    if tokio::time::timeout(
        CANCEL_TIMEOUT,
        greetd::write(stream, &Request::CancelSession),
    )
    .await
    .is_ok_and(|res| res.is_ok())
    {
        let _ = tokio::time::timeout(CANCEL_TIMEOUT, greetd::read::<Response>(stream)).await;
    }
}

async fn real(
    path: &std::path::Path,
    asked: &mut UnboundedReceiver<Request>,
    output: &mut Output,
    sigterm: &mut Option<Signal>,
) -> std::io::Result<StopReason> {
    let mut stream = tokio::select! {
        res = UnixStream::connect(path) => res?,
        () = recv_sigterm(sigterm) => return Ok(StopReason::Shutdown),
    };
    info!(path = %path.display(), "connected to greetd");
    let mut in_session = false;
    let mut started = false;
    loop {
        let request = tokio::select! {
            req = asked.recv() => match req {
                Some(req) => req,
                None => return Ok(StopReason::Lost),
            },
            () = recv_sigterm(sigterm) => {
                if in_session && !started {
                    cancel_on_shutdown(&mut stream).await;
                }
                return Ok(StopReason::Shutdown);
            }
        };
        let is_start = matches!(request, Request::StartSession { .. });
        match request {
            Request::CreateSession { .. } => {
                in_session = true;
                started = false;
            }
            Request::CancelSession => in_session = false,
            Request::PostAuthMessageResponse { .. } | Request::StartSession { .. } => {}
        }
        info!(?request, "to greetd");
        greetd::write(&mut stream, &request).await?;
        let response: Response = tokio::select! {
            res = greetd::read(&mut stream) => res?,
            () = recv_sigterm(sigterm) => {
                if in_session && !started {
                    cancel_on_shutdown(&mut stream).await;
                }
                return Ok(StopReason::Shutdown);
            }
        };
        if !matches!(response, Response::AuthMessage { .. }) {
            info!(?response, "from greetd");
        }
        if is_start && matches!(response, Response::Success) {
            started = true;
            in_session = false;
        }
        let _ = output.send(Update::Answer(response)).await;
    }
}

/// A greetd of its own: what PAM would say, in the same order.
async fn demo(
    asked: &mut UnboundedReceiver<Request>,
    output: &mut Output,
    sigterm: &mut Option<Signal>,
) -> StopReason {
    const LOCKED_AFTER: u32 = 3;
    let mut failures = 0;
    let mut pending: Vec<Response> = Vec::new();
    loop {
        let request = tokio::select! {
            req = asked.recv() => match req {
                Some(req) => req,
                None => return StopReason::Lost,
            },
            () = recv_sigterm(sigterm) => return StopReason::Shutdown,
        };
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
