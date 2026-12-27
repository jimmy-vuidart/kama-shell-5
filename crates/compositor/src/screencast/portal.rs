//! XDG ScreenCast backend. The portal frontend authenticates the app and
//! grants access to the selected PipeWire node through OpenPipeWireRemote.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::StreamExt;
use smithay::reexports::calloop::channel::Sender;
use tokio::sync::{oneshot, watch};
use tracing::{info, warn};
use zbus::fdo::{self, DBusProxy};
use zbus::message::Header;
use zbus::names::OwnedUniqueName;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, ObjectServer, interface};

use super::{CursorMode, Prompt, StreamInfo};

const SERVICE: &str = "org.freedesktop.impl.portal.desktop.coquille-screencast";
const FRONTEND: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const CONSENT_TIMEOUT: Duration = Duration::from_secs(60);
type Dict = HashMap<String, OwnedValue>;
type Response = (u32, Dict);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    CallerClosed,
    Cancelled,
    Failed,
}

impl End {
    fn response(self) -> Response {
        let code = match self {
            Self::CallerClosed | Self::Cancelled => 1,
            Self::Failed => 2,
        };
        (code, Dict::new())
    }
}

pub(super) struct Session {
    owner: OwnedUniqueName,
    pub app_id: String,
    phase: Mutex<Phase>,
    end: watch::Sender<Option<End>>,
}

enum Phase {
    Created,
    Selected(CursorMode),
    Started,
}

impl Session {
    pub fn end(&self, reason: End) {
        self.end.send_if_modified(|end| {
            if end.is_some() {
                return false;
            }
            *end = Some(reason);
            true
        });
    }

    pub fn ended(&self) -> bool {
        self.end.borrow().is_some()
    }

    async fn wait_end(&self) -> End {
        let mut end = self.end.subscribe();
        let value = end.wait_for(Option::is_some).await;
        value.ok().and_then(|reason| *reason).unwrap_or(End::Failed)
    }

    fn check_owner(&self, header: &Header<'_>) -> fdo::Result<()> {
        if header.sender() == Some(&*self.owner) {
            Ok(())
        } else {
            Err(fdo::Error::AccessDenied(
                "ScreenCast session owner required".into(),
            ))
        }
    }
}

/// Dropping the compositor's handle closes the D-Bus service and its objects.
pub(super) fn start(prompts: Sender<Prompt>) -> std::io::Result<oneshot::Sender<()>> {
    let (shutdown, done) = oneshot::channel();
    std::thread::Builder::new()
        .name("screencast-portal".into())
        .spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|rt| rt.block_on(serve(prompts, done)));
            if let Err(error) = result {
                warn!(%error, "ScreenCast portal unavailable");
            }
        })?;
    Ok(shutdown)
}

async fn serve(prompts: Sender<Prompt>, done: oneshot::Receiver<()>) -> anyhow::Result<()> {
    let conn = zbus::connection::Builder::session()?
        .serve_at(PATH, Portal { prompts })?
        .name(SERVICE)?
        .build()
        .await?;
    info!("ScreenCast portal ready");
    let _ = done.await;
    conn.close().await?;
    Ok(())
}

struct Portal {
    prompts: Sender<Prompt>,
}

#[interface(name = "org.freedesktop.impl.portal.ScreenCast")]
impl Portal {
    #[zbus(property)]
    fn available_source_types(&self) -> u32 {
        1 // MONITOR
    }

    #[zbus(property)]
    fn available_cursor_modes(&self) -> u32 {
        1 | 2 // hidden or embedded
    }

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        6
    }

    async fn create_session(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _options: Dict,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] conn: &Connection,
    ) -> fdo::Result<Response> {
        let dbus = DBusProxy::new(conn).await?;
        let owner = dbus
            .get_name_owner(FRONTEND.try_into().expect("valid service name"))
            .await?;
        if header.sender() != Some(&*owner) {
            return Err(fdo::Error::AccessDenied(
                "ScreenCast portal frontend required".into(),
            ));
        }
        let session = Arc::new(Session {
            owner,
            app_id,
            phase: Mutex::new(Phase::Created),
            end: watch::channel(None).0,
        });
        if !conn
            .object_server()
            .at(session_handle.clone(), SessionEndpoint(session.clone()))
            .await?
        {
            return Ok(End::Failed.response());
        }
        tokio::spawn(watch_session(conn.clone(), session_handle.clone(), session));
        Ok((
            0,
            Dict::from([(
                "session_id".into(),
                Value::from(session_handle.to_string())
                    .try_into()
                    .map_err(zbus::Error::from)?,
            )]),
        ))
    }

    async fn select_sources(
        &self,
        _handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        options: Dict,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> fdo::Result<Response> {
        let session = lookup(server, session_handle, &app_id, &header).await?;
        let types = number(&options, "types", 1);
        let cursor = match number(&options, "cursor_mode", 1) {
            1 => CursorMode::Hidden,
            2 => CursorMode::Embedded,
            _ => return Ok(End::Failed.response()),
        };
        let mut phase = session.phase.lock().unwrap();
        if types & 1 == 0 || !matches!(*phase, Phase::Created) {
            return Ok(End::Failed.response());
        }
        *phase = Phase::Selected(cursor);
        Ok((0, Dict::new()))
    }

    #[allow(clippy::too_many_arguments)] // D-Bus ScreenCast.Start signature.
    async fn start(
        &self,
        handle: OwnedObjectPath,
        session_handle: OwnedObjectPath,
        app_id: String,
        _parent_window: String,
        _options: Dict,
        #[zbus(header)] header: Header<'_>,
        #[zbus(object_server)] server: &ObjectServer,
    ) -> fdo::Result<Response> {
        let session = lookup(server, session_handle, &app_id, &header).await?;
        let cursor = {
            let mut phase = session.phase.lock().unwrap();
            let Phase::Selected(cursor) = *phase else {
                return Ok(End::Failed.response());
            };
            *phase = Phase::Started;
            cursor
        };
        if !server
            .at(handle.clone(), RequestEndpoint(session.clone()))
            .await?
        {
            return Ok(End::Failed.response());
        }
        let (reply, result) = oneshot::channel();
        let prompt = Prompt {
            session: session.clone(),
            cursor,
            reply,
        };
        let outcome = if self.prompts.send(prompt).is_err() {
            Err(End::Failed)
        } else {
            tokio::select! {
                biased;
                end = session.wait_end() => Err(end),
                result = tokio::time::timeout(CONSENT_TIMEOUT, result) => {
                    match result {
                        Ok(Ok(stream)) => Ok(stream),
                        Ok(Err(_)) => Err(End::Failed),
                        Err(_) => Err(End::Cancelled),
                    }
                }
            }
        };
        server.remove::<RequestEndpoint, _>(handle).await?;
        match outcome {
            Ok(stream) => Ok(stream.response().map_err(zbus::Error::from)?),
            Err(reason) => {
                session.end(reason);
                Ok(reason.response())
            }
        }
    }
}

fn number(options: &Dict, key: &str, default: u32) -> u32 {
    options
        .get(key)
        .map_or(default, |value| u32::try_from(value).unwrap_or(0))
}

impl StreamInfo {
    fn response(self) -> zbus::zvariant::Result<Response> {
        let rect = self.rect;
        let properties = Dict::from([
            ("position".into(), Value::new((rect.x, rect.y)).try_into()?),
            ("size".into(), Value::new((rect.w, rect.h)).try_into()?),
            ("source_type".into(), 1u32.into()),
            ("pipewire-serial".into(), self.serial.into()),
        ]);
        Ok((
            0,
            Dict::from([
                (
                    "streams".into(),
                    Value::new(vec![(self.node, properties)]).try_into()?,
                ),
                ("persist_mode".into(), 0u32.into()),
            ]),
        ))
    }
}

async fn lookup(
    server: &ObjectServer,
    path: OwnedObjectPath,
    app_id: &str,
    header: &Header<'_>,
) -> fdo::Result<Arc<Session>> {
    let object = server.interface::<_, SessionEndpoint>(path).await?;
    let session = object.get().await.0.clone();
    session.check_owner(header)?;
    if session.app_id != app_id || session.ended() {
        return Err(fdo::Error::AccessDenied(
            "Invalid ScreenCast session".into(),
        ));
    }
    Ok(session)
}

struct SessionEndpoint(Arc<Session>);

#[interface(name = "org.freedesktop.impl.portal.Session")]
impl SessionEndpoint {
    fn close(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.0.check_owner(&header)?;
        self.0.end(End::CallerClosed);
        Ok(())
    }

    #[zbus(signal)]
    async fn closed(signal_emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        1
    }
}

struct RequestEndpoint(Arc<Session>);

#[interface(name = "org.freedesktop.impl.portal.Request")]
impl RequestEndpoint {
    fn close(&self, #[zbus(header)] header: Header<'_>) -> fdo::Result<()> {
        self.0.check_owner(&header)?;
        self.0.end(End::CallerClosed);
        Ok(())
    }
}

async fn watch_session(conn: Connection, path: OwnedObjectPath, session: Arc<Session>) {
    let reason = tokio::select! {
        end = session.wait_end() => end,
        _ = watch_frontend(&conn, &session.owner) => {
            session.end(End::CallerClosed);
            End::CallerClosed
        }
    };
    let server = conn.object_server();
    if reason != End::CallerClosed
        && let Ok(emitter) = SignalEmitter::new(&conn, path.clone())
    {
        let _ = SessionEndpoint::closed(&emitter).await;
    }
    let _ = server.remove::<SessionEndpoint, _>(path).await;
}

async fn watch_frontend(conn: &Connection, owner: &OwnedUniqueName) -> zbus::Result<()> {
    let dbus = DBusProxy::new(conn).await?;
    let mut changes = dbus
        .receive_name_owner_changed_with_args(&[(0, FRONTEND)])
        .await?;
    let current = dbus
        .get_name_owner(FRONTEND.try_into().expect("valid service name"))
        .await?;
    if current == **owner {
        let _ = changes.next().await;
    }
    Ok(())
}
