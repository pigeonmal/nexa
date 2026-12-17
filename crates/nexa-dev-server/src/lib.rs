//! Authenticated loopback WebSocket server for Nexa development sessions.
//!
//! Only portable clients are supported: a client must negotiate
//! `program_delta_v1` and receives an NXPF portable baseline followed by
//! NXPD program deltas. Legacy Dev IR publication was removed; there is no
//! fallback frame a portable rejection can downgrade to.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use nexa_dev_protocol::{
    ClientMessage, Diagnostic, EditorRequest, PROGRAM_DELTA_V1, PROTOCOL_VERSION, ServerMessage,
    TargetPlatform, UpdateFormat, decode_client, encode_program_frame, encode_server,
};
use tungstenite::{Message, WebSocket, accept_with_config, protocol::WebSocketConfig};

// The blocking WebSocket read also waits on this interval before the loop can
// observe a newly published update. Keep that delivery bound small enough for
// interactive edits while avoiding a busy spin on connected dev clients.
const READ_TIMEOUT: Duration = Duration::from_millis(1);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);

// Editor navigation is best effort. A slow external editor must not
// accumulate an unbounded queue or block the client hot-reload loop.
const MAX_PENDING_EDITOR_REQUESTS: usize = 32;
const MAX_EDITOR_PATH_BYTES: usize = 16 * 1024;
// Clients send only small JSON controls, never portable programs. Bound both
// frames and reassembled messages before accepting/decoding such controls.
const MAX_INBOUND_CONTROL_BYTES: usize = 256 * 1024;

fn client_websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_INBOUND_CONTROL_BYTES))
        .max_frame_size(Some(MAX_INBOUND_CONTROL_BYTES))
}

#[derive(Clone)]
struct Client {
    target: TargetPlatform,
    sender: SyncSender<Arc<ClientUpdate>>,
}

/// One encoded broadcast frame shared by all clients that receive the update.
struct ClientUpdate {
    frame: Message,
    delta_revision: Option<u64>,
    close_after_send: bool,
}

impl ClientUpdate {
    fn is_superseded_by(&self, delivered_revision: u64) -> bool {
        self.delta_revision
            .is_some_and(|revision| revision <= delivered_revision)
    }
}

struct PortableBaseline {
    revision: u64,
    // Behind `Arc` so a publish can clone the (immutable) baseline inputs
    // under the lock in O(1) and apply/encode the candidate outside it;
    // identity (`Arc::ptr_eq`) detects a baseline replaced mid-publish.
    program: Arc<nexa_program::PortableProgram>,
    encoded: Message,
    declarations:
        Arc<std::collections::BTreeMap<nexa_program::DeclarationId, nexa_program::Declaration>>,
}

#[derive(Default)]
struct SharedState {
    sessions: HashSet<TargetPlatform>,
    diagnostics: HashMap<TargetPlatform, Vec<Diagnostic>>,
    clients: HashMap<u64, Client>,
    performance_overlay_enabled: bool,
    runtime_trace_enabled: bool,
    frame_fence_enabled: bool,
    portable_baselines: HashMap<TargetPlatform, PortableBaseline>,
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
    /// Bind an ephemeral TCP port on IPv4 loopback and start serving
    /// sessions for the given platforms. A session records only that the
    /// platform was started; portable baselines are installed separately via
    /// [`Self::publish_portable_baseline`].
    pub fn bind(targets: impl IntoIterator<Item = TargetPlatform>) -> Result<Self, String> {
        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .map_err(|error| format!("cannot bind Nexa dev server to loopback: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("cannot configure Nexa dev server: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("cannot read Nexa dev server address: {error}"))?;

        let mut state = SharedState::default();
        for target in targets {
            if !state.sessions.insert(target) {
                return Err(format!("duplicate dev session for {target:?}"));
            }
        }
        if state.sessions.is_empty() {
            return Err("Nexa dev server requires at least one platform session".to_owned());
        }

        let state = Arc::new(Mutex::new(state));
        let stopping = Arc::new(AtomicBool::new(false));
        let (editor_request_sender, editor_requests) =
            mpsc::sync_channel(MAX_PENDING_EDITOR_REQUESTS);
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

    /// Publish a typed sequence-token delta to clients that negotiated
    /// `program_delta_v1`.
    pub fn publish_program_delta(
        &self,
        target: TargetPlatform,
        delta: nexa_program::ProgramDelta,
    ) -> Result<(), String> {
        // Phase 1 (locked, O(1) clones): validate the audience and capture
        // the immutable baseline inputs.
        let (baseline_program, baseline_declarations, base_revision) = {
            let state = self
                .state
                .lock()
                .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
            if !state.sessions.contains(&target) {
                return Err(format!("no dev session was started for {target:?}"));
            }
            if !state.clients.values().any(|client| client.target == target) {
                return Err(format!(
                    "cannot publish typed ProgramDelta to {target:?}: no connected client negotiated {PROGRAM_DELTA_V1}"
                ));
            }
            let baseline = state.portable_baselines.get(&target).ok_or_else(|| {
                format!(
                    "cannot publish typed ProgramDelta to {target:?}: no portable baseline is installed"
                )
            })?;
            (
                Arc::clone(&baseline.program),
                Arc::clone(&baseline.declarations),
                baseline.revision,
            )
        };
        // Phase 2 (unlocked): apply, encode the candidate program, validate
        // the delta encoding, and pre-encode the broadcast frame. None of
        // this touches shared state; the inputs are immutable snapshots.
        delta
            .check_base(base_revision)
            .map_err(|error| format!("cannot publish typed ProgramDelta: {error:?}"))?;
        let candidate = delta
            .apply_to(&baseline_program, base_revision, &baseline_declarations)
            .map_err(|error| {
                format!("cannot apply typed ProgramDelta to retained baseline: {error:?}")
            })?;
        // `apply_to` already validated the candidate, so encode without the
        // redundant full re-validation `encode` performs.
        let next = delta.next_revision;
        let encoded = Message::Binary(
            nexa_dev_protocol::encode_validated_baseline(next, &candidate.program)?.into(),
        );
        let update = encode_update(&ServerMessage::ProgramDelta {
            delta: Box::new(delta),
        })?;
        // Phase 3 (locked): commit only if the baseline is still the exact
        // one prepared against. A client that disconnected meanwhile simply
        // misses the broadcast; the retained baseline still advances so a
        // reconnect receives the current program.
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        if !state.sessions.contains(&target) {
            return Err(format!("no dev session was started for {target:?}"));
        }
        let current = state.portable_baselines.get(&target).ok_or_else(|| {
            format!(
                "cannot publish typed ProgramDelta to {target:?}: no portable baseline is installed"
            )
        })?;
        if current.revision != base_revision || !Arc::ptr_eq(&current.program, &baseline_program) {
            return Err(format!(
                "cannot publish typed ProgramDelta to {target:?}: baseline changed while the delta was being prepared"
            ));
        }
        broadcast_encoded(&mut state, Some(target), update);
        state.portable_baselines.insert(
            target,
            PortableBaseline {
                revision: next,
                program: Arc::new(candidate.program),
                encoded,
                declarations: Arc::new(candidate.declarations),
            },
        );
        Ok(())
    }

    /// Install or replace the last known good portable baseline for a target.
    /// Sequence numbers are independent of any other revision stream.
    /// Connected clients must reconnect to receive a changed full baseline.
    pub fn publish_portable_baseline(
        &self,
        target: TargetPlatform,
        revision: u64,
        program: nexa_program::PortableProgram,
        declarations: std::collections::BTreeMap<
            nexa_program::DeclarationId,
            nexa_program::Declaration,
        >,
    ) -> Result<(), String> {
        program
            .validate_declarations(&declarations)
            .map_err(|error| format!("invalid portable baseline declarations: {error}"))?;
        program
            .validate()
            .map_err(|error| format!("cannot encode portable baseline: {error}"))?;
        let encoded = Message::Binary(
            nexa_dev_protocol::encode_validated_baseline(revision, &program)?.into(),
        );
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        if !state.sessions.contains(&target) {
            return Err(format!("no dev session was started for {target:?}"));
        }
        if state.clients.values().any(|client| client.target == target) {
            return Err(format!(
                "cannot replace portable baseline for {target:?} while typed clients are connected"
            ));
        }
        state.portable_baselines.insert(
            target,
            PortableBaseline {
                revision,
                program: Arc::new(program),
                encoded,
                declarations: Arc::new(declarations),
            },
        );
        Ok(())
    }

    /// Return whether a target currently has a connected portable host.
    pub fn has_program_delta_client(&self, target: TargetPlatform) -> Result<bool, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        Ok(state.clients.values().any(|client| client.target == target))
    }

    /// Return whether a valid portable baseline is retained for a target.
    pub fn has_portable_baseline(&self, target: TargetPlatform) -> Result<bool, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        Ok(state.portable_baselines.contains_key(&target))
    }

    /// Notify and disconnect clients when a source change cannot be
    /// represented by the portable delta contract. The retained baseline is
    /// dropped so a later host cannot attach to stale bytecode.
    pub fn require_program_delta_rebuild(
        &self,
        target: TargetPlatform,
        reason: impl Into<String>,
    ) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        state.portable_baselines.remove(&target);
        let update = encode_update(&ServerMessage::RebuildRequired {
            reason: reason.into(),
        })?;
        let typed_ids = state
            .clients
            .iter()
            .filter_map(|(id, client)| (client.target == target).then_some(*id))
            .collect::<Vec<_>>();
        for id in typed_ids {
            if let Some(client) = state.clients.remove(&id) {
                // Removing the sender closes the channel after its queued
                // RebuildRequired frame is delivered. A full queue still
                // closes the connection, preventing mixed program state.
                let _ = client.sender.try_send(Arc::clone(&update));
            }
        }
        Ok(())
    }

    /// Send compiler diagnostics without replacing the last-good baseline.
    pub fn publish_diagnostics(
        &self,
        target: TargetPlatform,
        diagnostics: Vec<Diagnostic>,
    ) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        if !state.sessions.contains(&target) {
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
    let delta_revision = match message {
        ServerMessage::ProgramDelta { delta } => Some(delta.next_revision),
        _ => None,
    };
    let frame = encode_frame(message)?;
    Ok(Arc::new(ClientUpdate {
        frame,
        delta_revision,
        close_after_send: matches!(message, ServerMessage::RebuildRequired { .. }),
    }))
}

fn encode_frame(message: &ServerMessage) -> Result<Message, String> {
    if let Some(frame) = encode_program_frame(message)? {
        return Ok(Message::Binary(frame.into()));
    }
    let frame = encode_server(message)
        .map_err(|error| format!("cannot encode Nexa dev control message: {error}"))?;
    Ok(Message::Text(frame.into()))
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
        client.sender.try_send(Arc::clone(&update)).is_ok()
    });
}

fn serve_client(
    stream: TcpStream,
    state: Arc<Mutex<SharedState>>,
    stopping: Arc<AtomicBool>,
    session_token: String,
    client_id: u64,
    editor_requests: SyncSender<EditorRequest>,
) {
    let _ = stream.set_nodelay(true);
    if stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT)).is_err()
    {
        return;
    }
    let mut websocket = match accept_with_config(stream, Some(client_websocket_config())) {
        Ok(websocket) => websocket,
        Err(error) => {
            eprintln!("Nexa dev WebSocket upgrade failed: {error}");
            return;
        }
    };

    let handshake_deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let target = loop {
        match websocket.read() {
            Ok(Message::Text(text)) => match decode_client(text.as_str()) {
                Ok(ClientMessage::Hello {
                    protocol_version,
                    session_token: supplied_token,
                    target,
                    update_formats,
                    ..
                }) => {
                    let token_ok = token_matches(&session_token, &supplied_token);
                    if !token_ok {
                        eprintln!("Nexa dev client hello rejected (token_match=false)");
                        let _ = websocket.close(None);
                        return;
                    }
                    if protocol_version != PROTOCOL_VERSION {
                        let reason = format!(
                            "Incompatible {target:?} dev runtime host (client protocol v{protocol_version}; server requires protocol v{PROTOCOL_VERSION}). Rebuild the dev host."
                        );
                        eprintln!("Nexa dev client hello rejected: {reason}");
                        let _ = send(&mut websocket, &ServerMessage::RebuildRequired { reason });
                        let _ = websocket.flush();
                        let _ = websocket.close(None);
                        return;
                    }
                    if !update_formats.contains(&UpdateFormat::ProgramDeltaV1) {
                        let reason = format!(
                            "The {target:?} dev runtime host did not negotiate {PROGRAM_DELTA_V1}; legacy update formats are no longer supported. Rebuild the dev host."
                        );
                        eprintln!("Nexa dev client hello rejected: {reason}");
                        let _ = send(&mut websocket, &ServerMessage::RebuildRequired { reason });
                        let _ = websocket.flush();
                        let _ = websocket.close(None);
                        return;
                    }
                    let rejection = state.lock().ok().and_then(|shared| {
                        if !shared.sessions.contains(&target) {
                            Some(format!(
                                "No dev session was started for {target:?}; rebuild the dev host."
                            ))
                        } else if !shared.portable_baselines.contains_key(&target) {
                            Some(format!(
                                "No portable baseline is installed for {target:?}; rebuild the dev host."
                            ))
                        } else {
                            None
                        }
                    });
                    if let Some(reason) = rejection {
                        let _ = send(&mut websocket, &ServerMessage::RebuildRequired { reason });
                        let _ = websocket.flush();
                        let _ = websocket.close(None);
                        return;
                    }
                    break target;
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
                if Instant::now() >= handshake_deadline {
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

    // A client that cannot consume this bounded queue reconnects and gets the
    // latest baseline. Publishing never waits for a slow or suspended host.
    let (updates_tx, updates_rx) = mpsc::sync_channel::<Arc<ClientUpdate>>(8);
    let setup = {
        let Ok(mut shared) = state.lock() else {
            let _ = websocket.close(None);
            return;
        };
        let rejection = if !shared.sessions.contains(&target) {
            Some(format!(
                "No dev session was started for {target:?}; rebuild the dev host."
            ))
        } else if !shared.portable_baselines.contains_key(&target) {
            Some(format!(
                "No portable baseline is installed for {target:?}; rebuild the dev host."
            ))
        } else {
            None
        };
        if let Some(reason) = rejection {
            Err(reason)
        } else {
            let baseline = shared
                .portable_baselines
                .get(&target)
                .map(|baseline| (baseline.revision, baseline.encoded.clone()))
                .expect("baseline checked above");
            shared.clients.insert(
                client_id,
                Client {
                    target,
                    sender: updates_tx,
                },
            );
            Ok((
                baseline,
                shared.diagnostics.get(&target).cloned().unwrap_or_default(),
                shared.performance_overlay_enabled,
                shared.runtime_trace_enabled,
                shared.frame_fence_enabled,
            ))
        }
    };
    let setup = match setup {
        Ok(setup) => setup,
        Err(reason) => {
            let _ = send(&mut websocket, &ServerMessage::RebuildRequired { reason });
            let _ = websocket.flush();
            let _ = websocket.close(None);
            return;
        }
    };
    let (
        (portable_revision, program),
        diagnostics,
        performance_overlay_enabled,
        runtime_trace_enabled,
        frame_fence_enabled,
    ) = setup;

    let revision = portable_revision.to_string();
    let welcome = ServerMessage::Welcome {
        protocol_version: PROTOCOL_VERSION,
        revision: revision.clone(),
        update_format: Some(UpdateFormat::ProgramDeltaV1),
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
    let initial_sent_at = Instant::now();
    if websocket.send(program).is_err() {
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

    let mut delivered_revision = portable_revision;
    let mut pending_revisions = VecDeque::with_capacity(64);
    let mut pending_delta_revisions = std::collections::HashSet::new();
    let mut pending_apply_times = HashMap::new();
    let mut pending_frame_times = HashMap::new();
    pending_revisions.push_back(revision.clone());
    pending_apply_times.insert(revision.clone(), initial_sent_at);
    pending_frame_times.insert(revision, initial_sent_at);
    while !stopping.load(Ordering::Acquire) {
        match updates_rx.recv_timeout(READ_TIMEOUT) {
            Ok(update) => {
                // A resync's full baseline can legitimately overtake
                // previously queued deltas. They are already represented
                // by the delivered baseline and must never be replayed.
                if update.is_superseded_by(delivered_revision) {
                    continue;
                }
                let sent_at = Instant::now();
                if websocket.send(update.frame.clone()).is_err() {
                    break;
                }
                let _ = websocket.flush();
                if let Some(next_revision) = update.delta_revision {
                    delivered_revision = next_revision;
                    let revision = next_revision.to_string();
                    pending_revisions.push_back(revision.clone());
                    pending_delta_revisions.insert(revision.clone());
                    pending_apply_times.insert(revision.clone(), sent_at);
                    pending_frame_times.insert(revision.clone(), sent_at);
                    println!(
                        "Nexa {} dev runtime received module {revision}.",
                        target_name(target)
                    );
                }
                if update.close_after_send {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }

        if pending_revisions.len() > 64
            && let Some(expired) = pending_revisions.pop_front()
        {
            pending_delta_revisions.remove(&expired);
            pending_apply_times.remove(&expired);
            pending_frame_times.remove(&expired);
        }

        match websocket.read() {
            Ok(Message::Text(text)) => match decode_client(text.as_str()) {
                Ok(ClientMessage::Acknowledge { revision }) => {
                    let elapsed = pending_apply_times
                        .remove(&revision)
                        .map(|sent_at| sent_at.elapsed().as_millis());
                    if pending_delta_revisions.remove(&revision) {
                        println!(
                            "Nexa {} dev runtime applied delta {revision}{}.",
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
                    let delivery = elapsed.map_or_else(
                        || "unknown".to_owned(),
                        |duration| format!("{:.1} ms", duration.as_secs_f64() * 1_000.0),
                    );
                    println!(
                        "Nexa {} dev runtime presented frame {frame_id} for {revision} in {delivery} after delivery.",
                        target_name(target),
                    );
                }
                Ok(ClientMessage::RequestFullModule) => {
                    // Portable resync: retransmit the retained baseline.
                    let baseline = state.lock().ok().and_then(|shared| {
                        // A dropped/unregistered connection can no longer
                        // receive every delta after a newer baseline.
                        if !shared.clients.contains_key(&client_id) {
                            return None;
                        }
                        shared
                            .portable_baselines
                            .get(&target)
                            .map(|baseline| (baseline.revision, baseline.encoded.clone()))
                    });
                    let Some((revision, frame)) = baseline else {
                        break;
                    };
                    let sent_at = Instant::now();
                    if websocket.send(frame).is_err() {
                        break;
                    }
                    delivered_revision = revision;
                    let revision = revision.to_string();
                    pending_revisions.clear();
                    pending_delta_revisions.clear();
                    pending_apply_times.clear();
                    pending_frame_times.clear();
                    pending_revisions.push_back(revision.clone());
                    pending_apply_times.insert(revision.clone(), sent_at);
                    pending_frame_times.insert(revision, sent_at);
                    continue;
                }
                Ok(ClientMessage::OpenInEditor { file, line, column }) => {
                    let _ = queue_editor_request(
                        &editor_requests,
                        EditorRequest { file, line, column },
                    );
                }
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

fn queue_editor_request(sender: &SyncSender<EditorRequest>, request: EditorRequest) -> bool {
    if request.file.is_empty()
        || request.file.len() > MAX_EDITOR_PATH_BYTES
        || request.line == 0
        || request.column == 0
    {
        return false;
    }
    // Never wait for the CLI to drain requests from the WebSocket reader.
    sender.try_send(request).is_ok()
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
    let frame = encode_frame(message).map_err(|error| {
        tungstenite::Error::Io(io::Error::new(io::ErrorKind::InvalidData, error))
    })?;
    websocket.send(frame)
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
mod tests {
    use super::*;

    #[test]
    fn client_control_limits_apply_to_frame_and_complete_message() {
        let config = client_websocket_config();
        assert_eq!(config.max_message_size, Some(MAX_INBOUND_CONTROL_BYTES));
        assert_eq!(config.max_frame_size, Some(MAX_INBOUND_CONTROL_BYTES));
        // A maximum-length path fits even if each JSON byte is an escape.
        assert!(MAX_EDITOR_PATH_BYTES * 6 < config.max_message_size.unwrap());
        assert_eq!(
            config.max_write_buffer_size,
            WebSocketConfig::default().max_write_buffer_size,
        );
    }

    #[test]
    fn editor_backlog_keeps_fifo_and_declines_extra_requests_without_waiting() {
        let (sender, receiver) = mpsc::sync_channel(MAX_PENDING_EDITOR_REQUESTS);
        let location = |line| EditorRequest {
            file: "Main.nx".into(),
            line,
            column: 1,
        };
        for index in 1..=MAX_PENDING_EDITOR_REQUESTS as u32 {
            assert!(queue_editor_request(&sender, location(index)));
        }
        let overflow_line = MAX_PENDING_EDITOR_REQUESTS as u32 + 1;
        assert!(!queue_editor_request(&sender, location(overflow_line)));
        for index in 1..=MAX_PENDING_EDITOR_REQUESTS as u32 {
            assert_eq!(receiver.try_recv().unwrap(), location(index));
        }
        assert!(receiver.try_recv().is_err());
        assert!(queue_editor_request(&sender, location(overflow_line)));
        assert_eq!(receiver.try_recv().unwrap(), location(overflow_line));
    }

    #[test]
    fn editor_path_bound_is_in_bytes_and_does_not_consume_a_queue_entry() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let location = |file| EditorRequest {
            file,
            line: 1,
            column: 1,
        };
        let maximum = "é".repeat(MAX_EDITOR_PATH_BYTES / 2);
        let too_large = format!("{maximum}x");
        assert!(!queue_editor_request(&sender, location(too_large)));
        assert!(queue_editor_request(&sender, location(maximum.clone())));
        assert_eq!(receiver.try_recv().unwrap().file, maximum);
    }

    #[test]
    fn resynced_baseline_supersedes_its_deltas_but_not_later_updates_or_controls() {
        let queued = |delta_revision| ClientUpdate {
            frame: Message::Text("unused".into()),
            delta_revision,
            close_after_send: false,
        };
        let resynced_revision = 13;
        assert!(queued(Some(12)).is_superseded_by(resynced_revision));
        assert!(queued(Some(13)).is_superseded_by(resynced_revision));
        assert!(!queued(Some(14)).is_superseded_by(resynced_revision));
        assert!(!queued(None).is_superseded_by(resynced_revision));
    }
}
