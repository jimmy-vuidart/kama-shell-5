//! Named-pipe IPC server for `coquille-win` (`\\.\pipe\coquille`).
//!
//! Runs a lightweight background Tokio runtime that accepts shell clients
//! (dock, settings), pushes `coquille_ipc::Event::State(Snapshot)` on every
//! state change, and forwards incoming `coquille_ipc::Command`s to the Win32
//! message-pump thread via `PostThreadMessageW`.

#![cfg(windows)]

use coquille_ipc::{Command, Event, Snapshot, decode, encode};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ServerOptions;
use tokio::sync::{broadcast, watch};
use tracing::{debug, info, warn};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_APP};

/// Posted to the Win32 message-pump thread whenever an IPC `Command` arrives.
pub const WM_IPC_COMMAND: u32 = WM_APP + 2;

/// Handle owned by the Win32 message-pump thread to publish snapshots, emit
/// discrete events, and read commands.
pub struct IpcServer {
    snapshots: watch::Sender<Snapshot>,
    events: broadcast::Sender<Event>,
    commands: mpsc::Receiver<Command>,
}

impl IpcServer {
    /// Spawns the background named-pipe server thread.
    pub fn start(pipe_path: PathBuf, initial: Snapshot, ui_thread_id: u32) -> Result<Self, String> {
        let (snap_tx, snap_rx) = watch::channel(initial);
        let (event_tx, _) = broadcast::channel(32);
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let event_tx_bg = event_tx.clone();

        thread::Builder::new()
            .name("coquille-win-ipc".to_owned())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(rt) => rt,
                    Err(err) => {
                        warn!(error = %err, "Failed to start IPC tokio runtime");
                        return;
                    }
                };
                rt.block_on(serve_loop(
                    pipe_path,
                    snap_rx,
                    event_tx_bg,
                    cmd_tx,
                    ui_thread_id,
                ));
            })
            .map_err(|e| format!("spawn IPC thread: {e}"))?;

        Ok(Self {
            snapshots: snap_tx,
            events: event_tx,
            commands: cmd_rx,
        })
    }

    /// Broadcasts `snapshot` to all connected clients if it differs from the previous one.
    pub fn publish(&self, snapshot: Snapshot) {
        self.snapshots.send_if_modified(|current| {
            if *current == snapshot {
                false
            } else {
                *current = snapshot;
                true
            }
        });
    }

    /// Broadcasts a discrete IPC event (e.g. `ToggleLauncher`, `ConfigChanged`) to all clients.
    pub fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    /// Drains all commands received from IPC clients without blocking.
    pub fn drain_commands(&self) -> Vec<Command> {
        let mut out = Vec::new();
        while let Ok(cmd) = self.commands.try_recv() {
            out.push(cmd);
        }
        out
    }
}

async fn serve_loop(
    pipe_path: PathBuf,
    snapshots: watch::Receiver<Snapshot>,
    events: broadcast::Sender<Event>,
    commands: mpsc::Sender<Command>,
    ui_thread_id: u32,
) {
    let mut first = true;
    info!(pipe = %pipe_path.display(), "IPC named pipe listening");

    loop {
        let mut opts = ServerOptions::new();
        if first {
            opts.first_pipe_instance(true);
        }
        let server = match opts.create(&pipe_path) {
            Ok(s) => {
                first = false;
                s
            }
            Err(err) => {
                warn!(pipe = %pipe_path.display(), error = %err, "Failed to create named pipe instance");
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                continue;
            }
        };

        if let Err(err) = server.connect().await {
            debug!(error = %err, "Named pipe connect error");
            continue;
        }

        debug!("IPC client connected");
        let client_snaps = snapshots.clone();
        let client_events = events.subscribe();
        let client_cmds = commands.clone();
        tokio::spawn(async move {
            handle_client(
                server,
                client_snaps,
                client_events,
                client_cmds,
                ui_thread_id,
            )
            .await;
        });
    }
}

async fn handle_client(
    pipe: tokio::net::windows::named_pipe::NamedPipeServer,
    mut snapshots: watch::Receiver<Snapshot>,
    mut events: broadcast::Receiver<Event>,
    commands: mpsc::Sender<Command>,
    ui_thread_id: u32,
) {
    let (reader, mut writer) = tokio::io::split(pipe);

    // Send the current full state immediately upon connection.
    let initial = Event::State(snapshots.borrow_and_update().clone());
    if writer.write_all(encode(&initial).as_bytes()).await.is_err() {
        return;
    }

    let mut lines = BufReader::new(reader).lines();
    loop {
        tokio::select! {
            changed = snapshots.changed() => {
                if changed.is_err() {
                    break;
                }
                let snap = snapshots.borrow_and_update().clone();
                let line = encode(&Event::State(snap));
                if writer.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
            ev = events.recv() => {
                match ev {
                    Ok(event) => {
                        let line = encode(&event);
                        if writer.write_all(line.as_bytes()).await.is_err() {
                            break;
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            line = lines.next_line() => {
                let Ok(Some(line)) = line else {
                    break;
                };
                match decode::<Command>(&line) {
                    Ok(cmd) => {
                        if commands.send(cmd).is_err() {
                            break;
                        }
                        // SAFETY: `PostThreadMessageW` is thread-safe and posts an app message to the UI loop.
                        #[allow(unsafe_code)]
                        unsafe {
                            let _ = PostThreadMessageW(ui_thread_id, WM_IPC_COMMAND, WPARAM(0), LPARAM(0));
                        }
                    }
                    Err(err) => debug!(error = %err, "Ignored unknown IPC command"),
                }
            }
        }
    }
    debug!("IPC client disconnected");
}
