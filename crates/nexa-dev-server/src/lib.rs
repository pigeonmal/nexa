//! Authenticated loopback WebSocket server for Nexa development sessions.

use std::{
    collections::{HashMap, VecDeque},
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use nexa_dev_ir::{DevDeltaOperation, DevProgram, JsonPatchKind};
use nexa_dev_protocol::{
    ClientMessage, Diagnostic, EditorRequest, PROTOCOL_VERSION, ServerMessage, TargetPlatform,
    decode_client, encode_server,
};
use tungstenite::{Bytes, Message, Utf8Bytes, WebSocket, accept};

// The blocking WebSocket read also waits on this interval before the loop can
// observe a newly published module. Keep that delivery bound small enough for
// interactive edits while avoiding a busy spin on connected dev clients.
const READ_TIMEOUT: Duration = Duration::from_millis(1);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone)]
struct Client {
    target: TargetPlatform,
    sender: Sender<Arc<ClientUpdate>>,
}

/// One encoded broadcast frame shared by all clients that receive the update.
struct ClientUpdate {
    frame: Utf8Bytes,
    revision: Option<String>,
    is_patch: bool,
}

/// Keep the last serialized IR shape so diffing a reload does not serialize the
/// previous full module again. The JSON and full-frame size are lazy because
/// a disconnected dev session only needs to retain its latest typed module.
struct PublishedModule {
    module: DevProgram,
    json: Option<serde_json::Value>,
    full_frame_len: Option<usize>,
}

#[derive(Clone, Copy)]
struct ReloadTiming {
    detected_at: Instant,
    compile_elapsed: Duration,
}

fn duration_percentile_ms(samples: &VecDeque<Duration>, fraction: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    let mut sorted = samples
        .iter()
        .map(|sample| sample.as_secs_f64() * 1_000.0)
        .collect::<Vec<_>>();
    sorted.sort_by(f64::total_cmp);
    let index = ((sorted.len() as f64 * fraction).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[index]
}

#[derive(Default)]
struct SharedState {
    modules: HashMap<TargetPlatform, PublishedModule>,
    reload_timings: HashMap<(TargetPlatform, String), ReloadTiming>,
    diagnostics: HashMap<TargetPlatform, Vec<Diagnostic>>,
    clients: HashMap<u64, Client>,
    performance_overlay_enabled: bool,
    runtime_trace_enabled: bool,
    frame_fence_enabled: bool,
}

/// Owns a local development server and its ephemeral authorization token.
/// The token must only be handed to the debug app instance launched by Nexa.
pub struct DevServer {
    address: SocketAddr,
    session_token: String,
    state: Arc<Mutex<SharedState>>,
    editor_requests: Receiver<EditorRequest>,
    stopping: Arc<AtomicBool>,
    listener_thread: Option<JoinHandle<()>>,
}

impl DevServer {
    /// Bind an ephemeral TCP port on IPv4 loopback and start serving the given
    /// platform-specific, last-known-good modules.
    pub fn bind(
        modules: impl IntoIterator<Item = (TargetPlatform, DevProgram)>,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .map_err(|error| format!("cannot bind Nexa dev server to loopback: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("cannot configure Nexa dev server: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("cannot read Nexa dev server address: {error}"))?;

        let mut state = SharedState::default();
        for (target, module) in modules {
            if module.protocol_version != nexa_dev_ir::DEV_IR_FORMAT_VERSION {
                return Err(format!(
                    "unsupported Dev IR format {}; this server supports {}",
                    module.protocol_version,
                    nexa_dev_ir::DEV_IR_FORMAT_VERSION
                ));
            }
            let json = serde_json::to_value(&module.module)
                .map_err(|error| format!("cannot cache the {target:?} dev module: {error}"))?;
            let full_frame_len = encode_update(&ServerMessage::FullModule {
                revision: module.revision.clone(),
                module: Box::new(module.clone()),
            })?
            .frame
            .len();
            if state
                .modules
                .insert(
                    target,
                    PublishedModule {
                        module,
                        json: Some(json),
                        full_frame_len: Some(full_frame_len),
                    },
                )
                .is_some()
            {
                return Err(format!("duplicate dev module for {target:?}"));
            }
        }
        if state.modules.is_empty() {
            return Err("Nexa dev server requires at least one platform module".to_owned());
        }

        let state = Arc::new(Mutex::new(state));
        let stopping = Arc::new(AtomicBool::new(false));
        let (editor_request_sender, editor_requests) = mpsc::channel();
        let session_token = uuid::Uuid::new_v4().simple().to_string();
        let listener_state = Arc::clone(&state);
        let listener_stopping = Arc::clone(&stopping);
        let listener_token = session_token.clone();
        let listener_thread = thread::Builder::new()
            .name("nexa-dev-server".to_owned())
            .spawn(move || {
                let next_client_id = AtomicU64::new(1);
                while !listener_stopping.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, peer)) => {
                            if !peer.ip().is_loopback() {
                                continue;
                            }
                            if stream.set_nonblocking(false).is_err() {
                                continue;
                            }
                            let _ = stream.set_nodelay(true);
                            let state = Arc::clone(&listener_state);
                            let stopping = Arc::clone(&listener_stopping);
                            let token = listener_token.clone();
                            let editor_requests = editor_request_sender.clone();
                            let client_id = next_client_id.fetch_add(1, Ordering::Relaxed);
                            let _ = thread::Builder::new()
                                .name("nexa-dev-client".to_owned())
                                .spawn(move || {
                                    serve_client(
                                        stream,
                                        state,
                                        stopping,
                                        token,
                                        client_id,
                                        editor_requests,
                                    );
                                });
                        }
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(20));
                        }
                        Err(_) => thread::sleep(Duration::from_millis(50)),
                    }
                }
            })
            .map_err(|error| format!("cannot start Nexa dev server thread: {error}"))?;

        Ok(Self {
            address,
            session_token,
            state,
            editor_requests,
            stopping,
            listener_thread: Some(listener_thread),
        })
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn session_token(&self) -> &str {
        &self.session_token
    }

    /// Return the next authenticated editor-open request, if one is waiting.
    pub fn try_recv_editor_request(&self) -> Option<EditorRequest> {
        self.editor_requests.try_recv().ok()
    }

    /// Publish a newly compiled module. The update is routed only to clients
    /// connected to the matching platform; this becomes the last-good module.
    pub fn publish_module(&self, target: TargetPlatform, module: DevProgram) -> Result<(), String> {
        self.publish_module_inner(target, module, None)
    }

    /// Publish an update with the file-event and compilation timestamps used
    /// to correlate native acknowledgement and first-presented-frame metrics.
    pub fn publish_module_with_timing(
        &self,
        target: TargetPlatform,
        module: DevProgram,
        detected_at: Instant,
        compile_elapsed: Duration,
    ) -> Result<(), String> {
        self.publish_module_inner(
            target,
            module,
            Some(ReloadTiming {
                detected_at,
                compile_elapsed,
            }),
        )
    }

    fn publish_module_inner(
        &self,
        target: TargetPlatform,
        module: DevProgram,
        reload_timing: Option<ReloadTiming>,
    ) -> Result<(), String> {
        if module.protocol_version != nexa_dev_ir::DEV_IR_FORMAT_VERSION {
            return Err(format!(
                "unsupported Dev IR format {}; this server supports {}",
                module.protocol_version,
                nexa_dev_ir::DEV_IR_FORMAT_VERSION
            ));
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        if !state.modules.contains_key(&target) {
            return Err(format!("no dev session was started for {target:?}"));
        }
        let has_client = state.clients.values().any(|client| client.target == target);
        if !has_client {
            state.modules.insert(
                target,
                PublishedModule {
                    module,
                    json: None,
                    // A disconnected update can change the module size by an
                    // arbitrary amount. Force a full publish after reconnect.
                    full_frame_len: None,
                },
            );
            state.diagnostics.remove(&target);
            return Ok(());
        }

        let revision = module.revision.clone();
        let patch = state.modules.get(&target).and_then(|previous| {
            previous.json.as_ref().map_or_else(
                || nexa_dev_ir::diff(&previous.module, &module),
                |previous_json| {
                    nexa_dev_ir::diff_module_with_values(&previous.module, previous_json, &module)
                },
            )
        });
        // A source edit can change comments or whitespace without changing
        // the typed module. Check the native IR before allocating a JSON tree
        // or recursively diffing it, while preserving the last revision known
        // to connected runtimes.
        if patch.as_ref().is_some_and(|patch| {
            patch.operations.is_empty()
                && patch.identities.is_none()
                && patch.translations.is_none()
                && patch.font_assets.is_none()
        }) {
            return Ok(());
        }
        if let Some(reload_timing) = reload_timing {
            state
                .reload_timings
                .insert((target, revision.clone()), reload_timing);
            if state.reload_timings.len() > 128
                && let Some(oldest_revision) = state.reload_timings.keys().next().cloned()
            {
                state.reload_timings.remove(&oldest_revision);
            }
        }
        let patch_message = patch
            .as_ref()
            .map(|patch| {
                encode_update(&ServerMessage::Patch {
                    patch: Box::new(patch.clone()),
                })
            })
            .transpose()?;
        let previous_full_frame_len = state
            .modules
            .get(&target)
            .and_then(|previous| previous.full_frame_len);
        // Tiny patches are guaranteed to be much smaller than a full module
        // frame at the last known size. Avoid cloning and encoding the full IR
        // on the common source-edit path; fall back to a full module for large
        // structural changes and refresh the cached size then.
        let patch_is_clearly_smaller = patch_message.as_ref().is_some_and(|patch| {
            previous_full_frame_len.is_some_and(|full_len| patch.frame.len() < full_len / 2)
        });
        let patch_state_applied = if patch_is_clearly_smaller {
            let operations = patch.as_ref().map(|patch| patch.operations.as_slice());
            state
                .modules
                .get_mut(&target)
                .and_then(|previous| previous.json.as_mut())
                .zip(operations)
                .is_some_and(|(json, operations)| apply_json_patch(json, operations).is_ok())
        } else {
            false
        };
        let (update, full_frame_len, module_json) =
            if patch_is_clearly_smaller && patch_state_applied {
                let previous = state
                    .modules
                    .get_mut(&target)
                    .ok_or_else(|| format!("no dev session was started for {target:?}"))?;
                (
                    patch_message.ok_or_else(|| "missing encoded Nexa dev patch".to_owned())?,
                    previous_full_frame_len,
                    previous.json.take(),
                )
            } else {
                if patch_is_clearly_smaller && let Some(previous) = state.modules.get_mut(&target) {
                    // A failed cache update must not leave the old typed module
                    // paired with a partially updated JSON view.
                    previous.json = None;
                }
                let full_update = encode_update(&ServerMessage::FullModule {
                    revision: revision.clone(),
                    module: Box::new(module.clone()),
                })?;
                let full_frame_len = full_update.frame.len();
                let module_json = serde_json::to_value(&module.module)
                    .map_err(|error| format!("cannot cache the {target:?} dev module: {error}"))?;
                (full_update, Some(full_frame_len), Some(module_json))
            };
        state.modules.insert(
            target,
            PublishedModule {
                module,
                json: module_json,
                full_frame_len,
            },
        );
        state.diagnostics.remove(&target);
        broadcast_encoded(&mut state, Some(target), update);
        broadcast(&mut state, Some(target), ServerMessage::Reload { revision })?;
        Ok(())
    }

    /// Send compiler diagnostics without replacing the last-good module.
    pub fn publish_diagnostics(
        &self,
        target: TargetPlatform,
        diagnostics: Vec<Diagnostic>,
    ) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        if !state.modules.contains_key(&target) {
            return Err(format!("no dev session was started for {target:?}"));
        }
        state.diagnostics.insert(target, diagnostics.clone());
        broadcast(
            &mut state,
            Some(target),
            ServerMessage::Diagnostics { diagnostics },
        )?;
        Ok(())
    }

    /// Ask all connected debug runtimes to relaunch their native host.
    pub fn publish_restart(&self, reason: impl Into<String>) {
        let message = ServerMessage::Restart {
            reason: reason.into(),
        };
        if let Ok(mut state) = self.state.lock() {
            let _ = broadcast(&mut state, None, message);
        }
    }

    /// Show or hide the development performance overlay in connected apps.
    pub fn set_performance_overlay(&self, enabled: bool) {
        let message = ServerMessage::PerformanceOverlay { enabled };
        if let Ok(mut state) = self.state.lock() {
            state.performance_overlay_enabled = enabled;
            let _ = broadcast(&mut state, None, message);
        }
    }

    /// Enable or disable opt-in, redacted runtime trace events in connected apps.
    pub fn set_runtime_trace(&self, enabled: bool) {
        let message = ServerMessage::RuntimeTrace { enabled };
        if let Ok(mut state) = self.state.lock() {
            state.runtime_trace_enabled = enabled;
            let _ = broadcast(&mut state, None, message);
        }
    }

    /// Enable or disable the test-only presented-frame fence.
    ///
    /// The fence never carries production payload: it is a harness handshake
    /// that tells the native host to report the revision of a frame it has
    /// actually rendered, so capture tooling never reads a stale frame after a
    /// module acknowledgement.
    pub fn set_frame_fence(&self, enabled: bool) {
        let message = ServerMessage::FrameFence { enabled };
        if let Ok(mut state) = self.state.lock() {
            state.frame_fence_enabled = enabled;
            let _ = broadcast(&mut state, None, message);
        }
    }
}

impl Drop for DevServer {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(thread) = self.listener_thread.take() {
            let _ = thread.join();
        }
    }
}

fn encode_update(message: &ServerMessage) -> Result<Arc<ClientUpdate>, String> {
    let (revision, is_patch) = match message {
        ServerMessage::FullModule { revision, .. } => (Some(revision.clone()), false),
        ServerMessage::Patch { patch } => (Some(patch.revision.clone()), true),
        _ => (None, false),
    };
    let frame = encode_server(message)
        .map_err(|error| format!("cannot encode Nexa dev update: {error}"))?;
    let frame = Utf8Bytes::try_from(Bytes::from(frame))
        .map_err(|error| format!("cannot encode Nexa dev update as UTF-8: {error}"))?;
    Ok(Arc::new(ClientUpdate {
        frame,
        revision,
        is_patch,
    }))
}

fn broadcast(
    state: &mut SharedState,
    target: Option<TargetPlatform>,
    message: ServerMessage,
) -> Result<(), String> {
    let update = encode_update(&message)?;
    broadcast_encoded(state, target, update);
    Ok(())
}

fn broadcast_encoded(
    state: &mut SharedState,
    target: Option<TargetPlatform>,
    update: Arc<ClientUpdate>,
) {
    state.clients.retain(|_, client| {
        if target.is_some_and(|target| target != client.target) {
            return true;
        }
        client.sender.send(Arc::clone(&update)).is_ok()
    });
}

fn serve_client(
    stream: TcpStream,
    state: Arc<Mutex<SharedState>>,
    stopping: Arc<AtomicBool>,
    session_token: String,
    client_id: u64,
    editor_requests: Sender<EditorRequest>,
) {
    let _ = stream.set_nodelay(true);
    if stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT)).is_err() {
        return;
    }
    let mut websocket = match accept(stream) {
        Ok(websocket) => websocket,
        Err(error) => {
            eprintln!("Nexa dev WebSocket upgrade failed: {error}");
            return;
        }
    };

    let handshake_deadline = std::time::Instant::now() + HANDSHAKE_TIMEOUT;
    let target = loop {
        match websocket.read() {
            Ok(Message::Text(text)) => match decode_client(text.as_str()) {
                Ok(ClientMessage::Hello {
                    protocol_version,
                    dev_ir_format_version,
                    session_token: supplied_token,
                    target,
                    ..
                }) => {
                    let token_ok = token_matches(&session_token, &supplied_token);
                    if !token_ok {
                        eprintln!("Nexa dev client hello rejected (token_match=false)");
                        let _ = websocket.close(None);
                        return;
                    }
                    let protocol_ok = protocol_version == PROTOCOL_VERSION;
                    let format_ok =
                        dev_ir_format_version == Some(nexa_dev_ir::DEV_IR_FORMAT_VERSION);
                    if protocol_ok && format_ok {
                        break target;
                    }
                    let reason = format!(
                        "Incompatible {target:?} dev runtime host (client protocol v{protocol_version}, Dev IR v{}; server requires protocol v{PROTOCOL_VERSION}, Dev IR v{}). Rebuild the dev host.",
                        dev_ir_format_version
                            .map_or_else(|| "missing".to_owned(), |v| v.to_string()),
                        nexa_dev_ir::DEV_IR_FORMAT_VERSION
                    );
                    eprintln!("Nexa dev client hello rejected: {reason}");
                    let _ = send(&mut websocket, &ServerMessage::RebuildRequired { reason });
                    let _ = websocket.flush();
                    let _ = websocket.close(None);
                    return;
                }
                _ => {
                    eprintln!("Nexa dev client closed or sent an invalid hello");
                    let _ = websocket.close(None);
                    return;
                }
            },
            Ok(message) => {
                let frame_kind = match message {
                    Message::Binary(_) => "binary",
                    Message::Ping(_) => "ping",
                    Message::Pong(_) => "pong",
                    Message::Close(_) => "close",
                    Message::Frame(_) => "raw frame",
                    Message::Text(_) => "text",
                };
                eprintln!("Nexa dev client sent a {frame_kind} frame before hello");
                let _ = websocket.close(None);
                return;
            }
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                if std::time::Instant::now() >= handshake_deadline {
                    eprintln!("Nexa dev client did not send hello before timeout");
                    let _ = websocket.close(None);
                    return;
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                eprintln!("Nexa dev client failed before hello: {error}");
                let _ = websocket.close(None);
                return;
            }
        }
    };
    eprintln!("Nexa dev client connected for {target:?}");

    let (updates_tx, updates_rx) = mpsc::channel::<Arc<ClientUpdate>>();
    let (
        module,
        diagnostics,
        performance_overlay_enabled,
        runtime_trace_enabled,
        frame_fence_enabled,
    ) = {
        let Ok(mut shared) = state.lock() else {
            let _ = websocket.close(None);
            return;
        };
        let Some(module) = shared
            .modules
            .get(&target)
            .map(|published| published.module.clone())
        else {
            let _ = websocket.close(None);
            return;
        };
        if let Some(published) = shared.modules.get_mut(&target) {
            if published.json.is_none() {
                published.json = serde_json::to_value(&published.module.module).ok();
            }
            if published.full_frame_len.is_none() {
                published.full_frame_len = encode_update(&ServerMessage::FullModule {
                    revision: published.module.revision.clone(),
                    module: Box::new(published.module.clone()),
                })
                .ok()
                .map(|u| u.frame.len());
            }
        }
        shared.clients.insert(
            client_id,
            Client {
                target,
                sender: updates_tx,
            },
        );
        (
            module,
            shared.diagnostics.get(&target).cloned().unwrap_or_default(),
            shared.performance_overlay_enabled,
            shared.runtime_trace_enabled,
            shared.frame_fence_enabled,
        )
    };

    let revision = module.revision.clone();
    let welcome = ServerMessage::Welcome {
        protocol_version: PROTOCOL_VERSION,
        dev_ir_format_version: Some(nexa_dev_ir::DEV_IR_FORMAT_VERSION),
        revision: revision.clone(),
    };
    if send(&mut websocket, &welcome).is_err() {
        unregister(&state, client_id);
        return;
    }
    // The runtime arms a frame fence only after receiving this message. Send
    // it before the initial module so the first rendered revision can release
    // the fence just like subsequent hot-reload updates do.
    if frame_fence_enabled
        && send(&mut websocket, &ServerMessage::FrameFence { enabled: true }).is_err()
    {
        unregister(&state, client_id);
        return;
    }
    let initial = ServerMessage::FullModule {
        revision: revision.clone(),
        module: Box::new(module),
    };
    let initial_sent_at = std::time::Instant::now();
    if send(&mut websocket, &initial).is_err() {
        unregister(&state, client_id);
        return;
    }
    if performance_overlay_enabled
        && send(
            &mut websocket,
            &ServerMessage::PerformanceOverlay { enabled: true },
        )
        .is_err()
    {
        unregister(&state, client_id);
        return;
    }
    if runtime_trace_enabled
        && send(
            &mut websocket,
            &ServerMessage::RuntimeTrace { enabled: true },
        )
        .is_err()
    {
        unregister(&state, client_id);
        return;
    }
    if !diagnostics.is_empty()
        && send(&mut websocket, &ServerMessage::Diagnostics { diagnostics }).is_err()
    {
        unregister(&state, client_id);
        return;
    }
    println!("Nexa {} dev runtime connected.", target_name(target));
    let _ = websocket.get_mut().set_nodelay(true);
    let _ = websocket.get_mut().set_read_timeout(Some(READ_TIMEOUT));

    let mut pending_patch_revisions = std::collections::HashSet::new();
    let mut pending_apply_times = HashMap::new();
    let mut pending_frame_times = HashMap::new();
    let mut recent_reload_frames = VecDeque::with_capacity(64);
    pending_apply_times.insert(revision.clone(), initial_sent_at);
    pending_frame_times.insert(revision, initial_sent_at);
    while !stopping.load(Ordering::Acquire) {
        match updates_rx.recv_timeout(READ_TIMEOUT) {
            Ok(update) => {
                let sent_at = std::time::Instant::now();
                if websocket.send(Message::Text(update.frame.clone())).is_err() {
                    break;
                }
                let _ = websocket.flush();
                if let Some(revision) = update.revision.as_ref() {
                    if update.is_patch {
                        pending_patch_revisions.insert(revision.clone());
                    } else {
                        pending_patch_revisions.remove(revision);
                    }
                    pending_apply_times.insert(revision.clone(), sent_at);
                    pending_frame_times.insert(revision.clone(), sent_at);
                    println!(
                        "Nexa {} dev runtime received module {revision}.",
                        target_name(target)
                    );
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        match websocket.read() {
            Ok(Message::Text(text)) => match decode_client(text.as_str()) {
                Ok(ClientMessage::Acknowledge { revision }) => {
                    let elapsed = pending_apply_times
                        .remove(&revision)
                        .map(|sent_at| sent_at.elapsed().as_millis());
                    if pending_patch_revisions.remove(&revision) {
                        println!(
                            "Nexa {} dev runtime applied patch {revision}{}.",
                            target_name(target),
                            elapsed.map_or_else(String::new, |millis| format!(" in {millis} ms"))
                        );
                    } else {
                        println!(
                            "Nexa {} dev runtime applied module {revision}{}.",
                            target_name(target),
                            elapsed.map_or_else(String::new, |millis| format!(" in {millis} ms"))
                        );
                    }
                }
                Ok(ClientMessage::FramePresented { revision, frame_id }) => {
                    let elapsed = pending_frame_times
                        .remove(&revision)
                        .map(|sent_at| sent_at.elapsed());
                    let reload_timing = state.lock().ok().and_then(|shared| {
                        shared
                            .reload_timings
                            .get(&(target, revision.clone()))
                            .copied()
                    });
                    let delivery = elapsed.map_or_else(
                        || "unknown".to_owned(),
                        |duration| format!("{:.1} ms", duration.as_secs_f64() * 1_000.0),
                    );
                    if let Some(reload_timing) = reload_timing {
                        let event_to_frame = reload_timing.detected_at.elapsed();
                        if elapsed.is_some() {
                            recent_reload_frames.push_back(event_to_frame);
                            if recent_reload_frames.len() > 64 {
                                recent_reload_frames.pop_front();
                            }
                        }
                        let rolling_percentiles = if recent_reload_frames.is_empty() {
                            String::new()
                        } else {
                            format!(
                                " rolling-save-to-frame p50 {:.1} ms / p95 {:.1} ms over {} reloads",
                                duration_percentile_ms(&recent_reload_frames, 0.50),
                                duration_percentile_ms(&recent_reload_frames, 0.95),
                                recent_reload_frames.len(),
                            )
                        };
                        println!(
                            "Nexa {} reload {revision}: first frame {frame_id}, file-event->frame {:.1} ms, compile {:.1} ms, delivery->frame {delivery}.{rolling_percentiles}",
                            target_name(target),
                            event_to_frame.as_secs_f64() * 1_000.0,
                            reload_timing.compile_elapsed.as_secs_f64() * 1_000.0,
                        );
                    } else {
                        println!(
                            "Nexa {} dev runtime presented frame {frame_id} for {revision} in {delivery} after delivery.",
                            target_name(target),
                        );
                    }
                }
                Ok(ClientMessage::RequestFullModule) => {
                    let module = state.lock().ok().and_then(|shared| {
                        shared
                            .modules
                            .get(&target)
                            .map(|published| published.module.clone())
                    });
                    let Some(module) = module else {
                        break;
                    };
                    let revision = module.revision.clone();
                    let message = ServerMessage::FullModule {
                        revision: revision.clone(),
                        module: Box::new(module),
                    };
                    pending_patch_revisions.remove(&revision);
                    let sent_at = std::time::Instant::now();
                    if send(&mut websocket, &message).is_err() {
                        break;
                    }
                    pending_apply_times.insert(revision.clone(), sent_at);
                    pending_frame_times.insert(revision.clone(), sent_at);
                }
                Ok(ClientMessage::OpenInEditor { file, line, column }) => {
                    if !file.is_empty() && line > 0 && column > 0 {
                        let _ = editor_requests.send(EditorRequest { file, line, column });
                    }
                }
                Ok(ClientMessage::Disconnect { .. }) => break,
                Ok(ClientMessage::Hello { .. }) => {
                    eprintln!(
                        "Nexa {} dev runtime sent a second handshake; closing session.",
                        target_name(target)
                    );
                    break;
                }
                Err(error) => {
                    eprintln!(
                        "Nexa {} dev runtime sent an invalid message: {error}",
                        target_name(target)
                    );
                    break;
                }
            },
            Ok(Message::Ping(payload)) => {
                if websocket.send(Message::Pong(payload)).is_err() {
                    break;
                }
            }
            Ok(Message::Close(_)) | Err(tungstenite::Error::ConnectionClosed) => break,
            Err(tungstenite::Error::Io(error))
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Ok(Message::Binary(_) | Message::Pong(_) | Message::Frame(_))
            | Err(tungstenite::Error::AlreadyClosed) => {
                break;
            }
            Err(_) => break,
        }
    }
    unregister(&state, client_id);
}

fn target_name(target: TargetPlatform) -> &'static str {
    match target {
        TargetPlatform::Ios => "iOS",
        TargetPlatform::Android => "Android",
    }
}

fn send<S: io::Read + io::Write>(
    websocket: &mut WebSocket<S>,
    message: &ServerMessage,
) -> Result<(), tungstenite::Error> {
    let frame = encode_server(message).map_err(|error| {
        tungstenite::Error::Io(io::Error::new(io::ErrorKind::InvalidData, error))
    })?;
    websocket.send(Message::Text(frame.into()))
}

fn apply_json_patch(
    root: &mut serde_json::Value,
    operations: &[DevDeltaOperation],
) -> Result<(), String> {
    for operation in operations {
        let value = match operation.op {
            JsonPatchKind::Set => operation
                .value
                .clone()
                .ok_or_else(|| format!("set operation has no value at {}", operation.path))?,
            JsonPatchKind::Remove => serde_json::Value::Null,
        };
        if operation.path.is_empty() {
            if matches!(operation.op, JsonPatchKind::Remove) {
                *root = serde_json::Value::Null;
            } else {
                *root = value;
            }
            continue;
        }
        let segments = operation
            .path
            .strip_prefix('/')
            .ok_or_else(|| format!("invalid JSON patch path {}", operation.path))?
            .split('/')
            .map(|segment| segment.replace("~1", "/").replace("~0", "~"))
            .collect::<Vec<_>>();
        let (last, parents) = segments
            .split_last()
            .ok_or_else(|| format!("invalid JSON patch path {}", operation.path))?;
        let parent = value_at_mut(root, parents)
            .ok_or_else(|| format!("missing JSON patch parent at {}", operation.path))?;
        match (parent, &operation.op) {
            (serde_json::Value::Object(object), JsonPatchKind::Set) => {
                object.insert(last.clone(), value);
            }
            (serde_json::Value::Array(array), JsonPatchKind::Set) => {
                let index = last
                    .parse::<usize>()
                    .map_err(|_| format!("invalid array index in {}", operation.path))?;
                if index == array.len() {
                    array.push(value);
                } else if let Some(slot) = array.get_mut(index) {
                    *slot = value;
                } else {
                    return Err(format!(
                        "array index is out of bounds in {}",
                        operation.path
                    ));
                }
            }
            (serde_json::Value::Object(object), JsonPatchKind::Remove) => {
                object.remove(last);
            }
            (serde_json::Value::Array(array), JsonPatchKind::Remove) => {
                let index = last
                    .parse::<usize>()
                    .map_err(|_| format!("invalid array index in {}", operation.path))?;
                if index >= array.len() {
                    return Err(format!(
                        "array index is out of bounds in {}",
                        operation.path
                    ));
                }
                array.remove(index);
            }
            _ => return Err(format!("invalid JSON patch parent at {}", operation.path)),
        }
    }
    Ok(())
}

fn value_at_mut<'a>(
    root: &'a mut serde_json::Value,
    segments: &[String],
) -> Option<&'a mut serde_json::Value> {
    let mut value = root;
    for segment in segments {
        value = match value {
            serde_json::Value::Object(object) => object.get_mut(segment)?,
            serde_json::Value::Array(array) => array.get_mut(segment.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(value)
}

fn unregister(state: &Arc<Mutex<SharedState>>, client_id: u64) {
    if let Ok(mut shared) = state.lock() {
        shared.clients.remove(&client_id);
    }
}

fn token_matches(expected: &str, supplied: &str) -> bool {
    if expected.len() != supplied.len() {
        return false;
    }
    expected
        .bytes()
        .zip(supplied.bytes())
        .fold(0u8, |difference, (left, right)| difference | (left ^ right))
        == 0
}

#[cfg(test)]
mod timing_tests {
    use super::duration_percentile_ms;
    use std::collections::VecDeque;
    use std::time::Duration;

    #[test]
    fn reload_latency_percentiles_use_nearest_rank_samples() {
        let samples = VecDeque::from([
            Duration::from_millis(10),
            Duration::from_millis(20),
            Duration::from_millis(30),
            Duration::from_millis(40),
        ]);

        assert_eq!(duration_percentile_ms(&samples, 0.50), 20.0);
        assert_eq!(duration_percentile_ms(&samples, 0.95), 40.0);
        assert_eq!(duration_percentile_ms(&VecDeque::new(), 0.95), 0.0);
    }
}
