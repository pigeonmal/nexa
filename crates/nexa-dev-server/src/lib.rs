//! Authenticated loopback WebSocket server for Nexa development sessions.

use std::{
    collections::{HashMap, VecDeque},
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use nexa_dev_ir::DevProgram;
use nexa_dev_protocol::{
    ClientMessage, Diagnostic, EditorRequest, PROGRAM_DELTA_V1, PROTOCOL_VERSION, ServerMessage,
    TargetPlatform, UpdateFormat, decode_client, encode_program_frame, encode_server,
};
use tungstenite::{Message, WebSocket, accept};

// The blocking WebSocket read also waits on this interval before the loop can
// observe a newly published module. Keep that delivery bound small enough for
// interactive edits while avoiding a busy spin on connected dev clients.
const READ_TIMEOUT: Duration = Duration::from_millis(1);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Clone)]
struct Client {
    target: TargetPlatform,
    program_delta_v1: bool,
    sender: SyncSender<Arc<ClientUpdate>>,
}

/// One encoded broadcast frame shared by all clients that receive the update.
struct ClientUpdate {
    frame: Message,
    revision: Option<String>,
    is_delta: bool,
    close_after_send: bool,
}

/// The latest typed program and the last measured snapshot size. Clients
/// that reconnect or fall behind can request a fresh snapshot at any point.
struct PublishedModule {
    module: Arc<DevProgram>,
    full_frame_len: Option<usize>,
}

struct PortableBaseline {
    revision: u64,
    // Behind `Arc` so a publish can clone the (immutable) baseline inputs
    // under the lock in O(1) and apply/encode the candidate outside it;
    // identity (`Arc::ptr_eq`) detects a baseline replaced mid-publish.
    program: Arc<nexa_program::PortableProgram>,
    encoded: Vec<u8>,
    declarations:
        Arc<std::collections::BTreeMap<nexa_program::DeclarationId, nexa_program::Declaration>>,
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
    reload_timing_order: VecDeque<(TargetPlatform, String)>,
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
    /// Bind an ephemeral TCP port on IPv4 loopback and start serving the given
    /// platform-specific, last-known-good modules.
    pub fn bind<P: Into<Arc<DevProgram>>>(
        modules: impl IntoIterator<Item = (TargetPlatform, P)>,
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
            let module = module.into();
            if module.protocol_version != nexa_dev_ir::DEV_IR_FORMAT_VERSION {
                return Err(format!(
                    "unsupported Dev IR format {}; this server supports {}",
                    module.protocol_version,
                    nexa_dev_ir::DEV_IR_FORMAT_VERSION
                ));
            }
            if state
                .modules
                .insert(
                    target,
                    PublishedModule {
                        module,
                        full_frame_len: None,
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
    pub fn publish_module(
        &self,
        target: TargetPlatform,
        module: impl Into<Arc<DevProgram>>,
    ) -> Result<(), String> {
        self.publish_module_inner(target, module.into(), None)
    }

    /// Publish a typed sequence-token delta to clients that negotiated
    /// `program_delta_v1`. Rejects the update while any legacy client is
    /// connected to this target, so no client silently misses a revision.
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
            if !state.modules.contains_key(&target) {
                return Err(format!("no dev session was started for {target:?}"));
            }
            if state
                .clients
                .values()
                .any(|client| client.target == target && !client.program_delta_v1)
            {
                return Err(format!(
                    "cannot publish typed ProgramDelta to {target:?}: a connected client did not negotiate {PROGRAM_DELTA_V1}"
                ));
            }
            if !state
                .clients
                .values()
                .any(|client| client.target == target && client.program_delta_v1)
            {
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
        let encoded = candidate
            .program
            .encode_validated()
            .map_err(|error| format!("cannot encode typed ProgramDelta candidate: {error}"))?;
        // Frame-size guard replacing the former discarded
        // `encode_program_frame(PortableBaseline { program: encoded.clone() })`
        // validation, which copied the whole program into a frame only to
        // throw it away. `encode_program_frame` fails a baseline frame iff
        // `16 + program.len()` exceeds its 32 MiB cap, so check the length
        // directly and keep the bytes for the retained baseline.
        if encoded.len() > 32 * 1024 * 1024 - 16 {
            return Err(format!(
                "cannot publish typed ProgramDelta to {target:?}: portable baseline frame exceeds 32 MiB"
            ));
        }
        // The delta's own validation/encoding happens once inside
        // `encode_update` below (via `encode_program_frame`); the former
        // standalone `delta.encode()` here re-ran both and discarded the
        // bytes. Errors still surface before any state mutation (phase 3).
        let next = delta.next_revision;
        let update = encode_update(&ServerMessage::ProgramDelta {
            delta: Box::new(delta),
        })?;
        // Phase 3 (locked): commit only if the baseline is still the exact
        // one prepared against and no legacy client joined meanwhile. A
        // typed client that disconnected meanwhile simply misses the
        // broadcast; the retained baseline still advances so a reconnect
        // receives the current program.
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        if !state.modules.contains_key(&target) {
            return Err(format!("no dev session was started for {target:?}"));
        }
        if state
            .clients
            .values()
            .any(|client| client.target == target && !client.program_delta_v1)
        {
            return Err(format!(
                "cannot publish typed ProgramDelta to {target:?}: a connected client did not negotiate {PROGRAM_DELTA_V1}"
            ));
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
    /// Sequence numbers are independent of Dev IR revisions. Connected typed
    /// clients must reconnect to receive a changed full baseline.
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
        let encoded = program
            .encode()
            .map_err(|error| format!("cannot encode portable baseline: {error}"))?;
        nexa_dev_protocol::encode_program_frame(&ServerMessage::PortableBaseline {
            revision,
            program: encoded.clone(),
        })?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        if !state.modules.contains_key(&target) {
            return Err(format!("no dev session was started for {target:?}"));
        }
        if state
            .clients
            .values()
            .any(|client| client.target == target && client.program_delta_v1)
        {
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

    /// Return whether a target currently has an opted-in typed portable host.
    pub fn has_program_delta_client(&self, target: TargetPlatform) -> Result<bool, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        Ok(state
            .clients
            .values()
            .any(|client| client.target == target && client.program_delta_v1))
    }

    /// Return whether a valid portable baseline is retained for a target.
    pub fn has_portable_baseline(&self, target: TargetPlatform) -> Result<bool, String> {
        let state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        Ok(state.portable_baselines.contains_key(&target))
    }

    /// Retain the newest Dev IR snapshot for a future legacy connection
    /// without mixing a Dev IR frame into a typed client's update stream.
    pub fn retain_dev_module_for_reconnect(
        &self,
        target: TargetPlatform,
        module: impl Into<Arc<DevProgram>>,
    ) -> Result<(), String> {
        let module = module.into();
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
        state.modules.insert(
            target,
            PublishedModule {
                module,
                full_frame_len: None,
            },
        );
        Ok(())
    }

    /// Notify and disconnect typed clients when a source change cannot be
    /// represented by the portable delta contract. The retained Dev IR module
    /// is managed separately so a later legacy host receives current source.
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
            .filter_map(|(id, client)| {
                (client.target == target && client.program_delta_v1).then_some(*id)
            })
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

    /// Publish an update with the file-event and compilation timestamps used
    /// to correlate native acknowledgement and first-presented-frame metrics.
    pub fn publish_module_with_timing(
        &self,
        target: TargetPlatform,
        module: impl Into<Arc<DevProgram>>,
        detected_at: Instant,
        compile_elapsed: Duration,
    ) -> Result<(), String> {
        self.publish_module_inner(
            target,
            module.into(),
            Some(ReloadTiming {
                detected_at,
                compile_elapsed,
            }),
        )
    }

    fn publish_module_inner(
        &self,
        target: TargetPlatform,
        module: Arc<DevProgram>,
        reload_timing: Option<ReloadTiming>,
    ) -> Result<(), String> {
        if module.protocol_version != nexa_dev_ir::DEV_IR_FORMAT_VERSION {
            return Err(format!(
                "unsupported Dev IR format {}; this server supports {}",
                module.protocol_version,
                nexa_dev_ir::DEV_IR_FORMAT_VERSION
            ));
        }
        // Optimistic path: capture the previous module under the lock, then
        // diff + encode outside it (both are pure functions of immutable
        // inputs). The commit re-verifies that the previous module is still
        // current and no ProgramDeltaV1 client appeared; on any mismatch
        // the locked implementation below replays the publish from scratch.
        let (previous, previous_full_frame_len) = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
            if !state.modules.contains_key(&target) {
                return Err(format!("no dev session was started for {target:?}"));
            }
            if state
                .clients
                .values()
                .any(|client| client.target == target && client.program_delta_v1)
            {
                return Err(format!(
                    "cannot publish Dev IR to {target:?} while ProgramDeltaV1 clients are connected"
                ));
            }
            let has_client = state.clients.values().any(|client| client.target == target);
            if !has_client {
                // No encode needed on this path; publish inline.
                state.portable_baselines.remove(&target);
                state.modules.insert(
                    target,
                    PublishedModule {
                        module,
                        full_frame_len: None,
                    },
                );
                state.diagnostics.remove(&target);
                return Ok(());
            }
            let previous = state
                .modules
                .get(&target)
                .map(|published| Arc::clone(&published.module));
            let previous_full_frame_len = state
                .modules
                .get(&target)
                .and_then(|published| published.full_frame_len);
            (previous, previous_full_frame_len)
        };
        let Some(previous) = previous else {
            return self.publish_module_locked(target, module, reload_timing);
        };
        let delta = nexa_dev_ir::diff(&previous, &module);
        let is_empty_delta = delta.as_ref().is_some_and(|delta| {
            delta.replacements.is_empty()
                && delta.removals.is_empty()
                && delta.orderings.is_empty()
                && delta.module_updates.is_empty()
                && delta.function_bodies.is_empty()
                && delta.resource_replacements.is_empty()
                && delta.resource_removals.is_empty()
                && delta.identities.is_none()
        });
        let revision = module.revision.clone();
        // Pre-encode everything the commit needs, outside the lock.
        let prepared = if is_empty_delta {
            None
        } else {
            let delta_message = delta
                .map(|delta| {
                    encode_update(&ServerMessage::Delta {
                        delta: Box::new(delta),
                    })
                })
                .transpose()?;
            let delta_is_clearly_smaller = delta_message.as_ref().is_some_and(|delta| {
                previous_full_frame_len.is_some_and(|full_len| delta.frame.len() < full_len / 2)
            });
            let (update, full_frame_len) = if delta_is_clearly_smaller {
                (
                    delta_message.ok_or_else(|| "missing encoded Nexa dev delta".to_owned())?,
                    previous_full_frame_len,
                )
            } else {
                let full_update = encode_snapshot(&module)?;
                let full_frame_len = full_update.frame.len();
                (full_update, Some(full_frame_len))
            };
            let reload_update = encode_update(&ServerMessage::Reload {
                revision: revision.clone(),
            })?;
            Some((update, full_frame_len, reload_update))
        };
        let empty_diagnostics_update = if is_empty_delta {
            Some(encode_update(&ServerMessage::Diagnostics {
                diagnostics: Vec::new(),
            })?)
        } else {
            None
        };
        // Commit under the lock, guarded by identity checks.
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Nexa dev server state is unavailable".to_owned())?;
        let still_current = state
            .modules
            .get(&target)
            .is_some_and(|published| Arc::ptr_eq(&published.module, &previous))
            && !state
                .clients
                .values()
                .any(|client| client.target == target && client.program_delta_v1);
        if !still_current {
            drop(state);
            return self.publish_module_locked(target, module, reload_timing);
        }
        // A Dev IR publication advances a separate revision stream. Drop any
        // portable baseline so a later typed client cannot attach to stale
        // bytecode after the source watcher has published newer IR.
        state.portable_baselines.remove(&target);
        if is_empty_delta {
            if state.diagnostics.remove(&target).is_some() {
                broadcast_encoded(
                    &mut state,
                    Some(target),
                    empty_diagnostics_update.expect("empty-delta diagnostics pre-encoded"),
                );
            }
            return Ok(());
        }
        let (update, full_frame_len, reload_update) =
            prepared.expect("non-empty delta prepared above");
        if let Some(reload_timing) = reload_timing {
            let key = (target, revision.clone());
            if !state.reload_timings.contains_key(&key) {
                state.reload_timing_order.push_back(key.clone());
            }
            state.reload_timings.insert(key, reload_timing);
            if state.reload_timing_order.len() > 128
                && let Some(expired) = state.reload_timing_order.pop_front()
            {
                state.reload_timings.remove(&expired);
            }
        }
        state.modules.insert(
            target,
            PublishedModule {
                module,
                full_frame_len,
            },
        );
        state.diagnostics.remove(&target);
        broadcast_encoded(&mut state, Some(target), update);
        broadcast_encoded(&mut state, Some(target), reload_update);
        Ok(())
    }

    /// Locked Dev IR publish. Fallback for the optimistic path when shared
    /// state changed mid-preparation; semantically identical.
    fn publish_module_locked(
        &self,
        target: TargetPlatform,
        module: Arc<DevProgram>,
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
        if state
            .clients
            .values()
            .any(|client| client.target == target && client.program_delta_v1)
        {
            return Err(format!(
                "cannot publish Dev IR to {target:?} while ProgramDeltaV1 clients are connected"
            ));
        }
        // A Dev IR publication advances a separate revision stream. Drop any
        // portable baseline so a later typed client cannot attach to stale
        // bytecode after the source watcher has published newer IR.
        state.portable_baselines.remove(&target);
        let has_client = state.clients.values().any(|client| client.target == target);
        if !has_client {
            state.modules.insert(
                target,
                PublishedModule {
                    module,
                    full_frame_len: None,
                },
            );
            state.diagnostics.remove(&target);
            return Ok(());
        }

        let revision = module.revision.clone();
        let delta = state
            .modules
            .get(&target)
            .and_then(|previous| nexa_dev_ir::diff(&previous.module, &module));
        // A formatting-only edit does not advance the installed revision.
        // It can still repair a compile failure and clear the diagnostics.
        if delta.as_ref().is_some_and(|delta| {
            delta.replacements.is_empty()
                && delta.removals.is_empty()
                && delta.orderings.is_empty()
                && delta.module_updates.is_empty()
                && delta.function_bodies.is_empty()
                && delta.resource_replacements.is_empty()
                && delta.resource_removals.is_empty()
                && delta.identities.is_none()
        }) {
            if state.diagnostics.remove(&target).is_some() {
                broadcast(
                    &mut state,
                    Some(target),
                    ServerMessage::Diagnostics {
                        diagnostics: Vec::new(),
                    },
                )?;
            }
            return Ok(());
        }
        if let Some(reload_timing) = reload_timing {
            let key = (target, revision.clone());
            if !state.reload_timings.contains_key(&key) {
                state.reload_timing_order.push_back(key.clone());
            }
            state.reload_timings.insert(key, reload_timing);
            if state.reload_timing_order.len() > 128
                && let Some(expired) = state.reload_timing_order.pop_front()
            {
                state.reload_timings.remove(&expired);
            }
        }
        let delta_message = delta
            .map(|delta| {
                encode_update(&ServerMessage::Delta {
                    delta: Box::new(delta),
                })
            })
            .transpose()?;
        let previous_full_frame_len = state
            .modules
            .get(&target)
            .and_then(|previous| previous.full_frame_len);
        // Tiny deltas are guaranteed to be much smaller than a full module
        // frame at the last known size. Avoid cloning and encoding the full IR
        // on the common source-edit path; fall back to a full module for large
        // structural changes and refresh the cached size then.
        let delta_is_clearly_smaller = delta_message.as_ref().is_some_and(|delta| {
            previous_full_frame_len.is_some_and(|full_len| delta.frame.len() < full_len / 2)
        });
        let (update, full_frame_len) = if delta_is_clearly_smaller {
            (
                delta_message.ok_or_else(|| "missing encoded Nexa dev delta".to_owned())?,
                previous_full_frame_len,
            )
        } else {
            let full_update = encode_snapshot(&module)?;
            let full_frame_len = full_update.frame.len();
            (full_update, Some(full_frame_len))
        };
        state.modules.insert(
            target,
            PublishedModule {
                module,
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

fn encode_snapshot(module: &DevProgram) -> Result<Arc<ClientUpdate>, String> {
    let frame = nexa_dev_protocol::encode_snapshot(module)?;
    Ok(Arc::new(ClientUpdate {
        frame: Message::Binary(frame.into()),
        revision: Some(module.revision.clone()),
        is_delta: false,
        close_after_send: false,
    }))
}

fn encode_update(message: &ServerMessage) -> Result<Arc<ClientUpdate>, String> {
    let (revision, is_delta) = match message {
        ServerMessage::FullModule { revision, .. } => (Some(revision.clone()), false),
        ServerMessage::Delta { delta } => (Some(delta.revision.clone()), true),
        ServerMessage::ProgramDelta { delta } => (Some(delta.next_revision.to_string()), true),
        _ => (None, false),
    };
    let frame = encode_frame(message)?;
    Ok(Arc::new(ClientUpdate {
        frame,
        revision,
        is_delta,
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
    editor_requests: Sender<EditorRequest>,
) {
    let _ = stream.set_nodelay(true);
    if stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT)).is_err()
        || stream.set_write_timeout(Some(HANDSHAKE_TIMEOUT)).is_err()
    {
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
    let (target, program_delta_v1) = loop {
        match websocket.read() {
            Ok(Message::Text(text)) => match decode_client(text.as_str()) {
                Ok(ClientMessage::Hello {
                    protocol_version,
                    dev_ir_format_version,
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
                    let protocol_ok = protocol_version == PROTOCOL_VERSION;
                    let format_ok =
                        dev_ir_format_version == Some(nexa_dev_ir::DEV_IR_FORMAT_VERSION);
                    if protocol_ok && format_ok {
                        let requested_program_delta =
                            update_formats.contains(&UpdateFormat::ProgramDeltaV1);
                        let baseline_available = state
                            .lock()
                            .ok()
                            .is_some_and(|shared| shared.portable_baselines.contains_key(&target));
                        if requested_program_delta && !baseline_available {
                            let reason = format!(
                                "No portable baseline is installed for {target:?}; rebuild the dev host."
                            );
                            let _ =
                                send(&mut websocket, &ServerMessage::RebuildRequired { reason });
                            let _ = websocket.flush();
                            let _ = websocket.close(None);
                            return;
                        }
                        break (target, requested_program_delta);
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

    // A client that cannot consume this bounded queue reconnects and gets the
    // latest snapshot. Publishing never waits for a slow or suspended host.
    let (updates_tx, updates_rx) = mpsc::sync_channel::<Arc<ClientUpdate>>(8);
    let setup = {
        let Ok(mut shared) = state.lock() else {
            let _ = websocket.close(None);
            return;
        };
        let rejection = if program_delta_v1 && !shared.portable_baselines.contains_key(&target) {
            Some(format!(
                "No portable baseline is installed for {target:?}; rebuild the dev host."
            ))
        } else if shared
            .clients
            .values()
            .any(|client| client.target == target && client.program_delta_v1 != program_delta_v1)
        {
            Some(format!(
                "Cannot mix Dev IR and ProgramDeltaV1 clients for {target:?}; stop the existing host before switching update formats."
            ))
        } else {
            None
        };
        if let Some(reason) = rejection {
            Err(reason)
        } else if let Some(module) = shared
            .modules
            .get(&target)
            .map(|published| published.module.clone())
        {
            shared.clients.insert(
                client_id,
                Client {
                    target,
                    program_delta_v1,
                    sender: updates_tx,
                },
            );
            Ok(Some((
                module,
                if program_delta_v1 {
                    shared
                        .portable_baselines
                        .get(&target)
                        .map(|baseline| (baseline.revision, baseline.encoded.clone()))
                } else {
                    None
                },
                shared.diagnostics.get(&target).cloned().unwrap_or_default(),
                shared.performance_overlay_enabled,
                shared.runtime_trace_enabled,
                shared.frame_fence_enabled,
            )))
        } else {
            Ok(None)
        }
    };
    let setup = match setup {
        Ok(Some(setup)) => setup,
        Ok(None) => {
            let _ = websocket.close(None);
            return;
        }
        Err(reason) => {
            let _ = send(&mut websocket, &ServerMessage::RebuildRequired { reason });
            let _ = websocket.flush();
            let _ = websocket.close(None);
            return;
        }
    };
    let (
        module,
        portable_baseline,
        diagnostics,
        performance_overlay_enabled,
        runtime_trace_enabled,
        frame_fence_enabled,
    ) = setup;

    let revision = portable_baseline.as_ref().map_or_else(
        || module.revision.clone(),
        |(revision, _)| revision.to_string(),
    );
    let welcome = ServerMessage::Welcome {
        protocol_version: PROTOCOL_VERSION,
        dev_ir_format_version: Some(nexa_dev_ir::DEV_IR_FORMAT_VERSION),
        revision: revision.clone(),
        update_format: program_delta_v1.then_some(UpdateFormat::ProgramDeltaV1),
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
    let initial_send = if let Some((portable_revision, program)) = portable_baseline {
        send(
            &mut websocket,
            &ServerMessage::PortableBaseline {
                revision: portable_revision,
                program,
            },
        )
        .map_err(|error| error.to_string())
    } else {
        let Ok(initial) = encode_snapshot(&module) else {
            unregister(&state, client_id);
            return;
        };
        remember_snapshot_size(&state, target, &revision, initial.frame.len());
        websocket
            .send(initial.frame.clone())
            .map_err(|error| error.to_string())
    };
    if initial_send.is_err() {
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

    let mut pending_revisions = VecDeque::with_capacity(64);
    let mut pending_delta_revisions = std::collections::HashSet::new();
    let mut pending_apply_times = HashMap::new();
    let mut pending_frame_times = HashMap::new();
    let mut recent_reload_frames = VecDeque::with_capacity(64);
    pending_revisions.push_back(revision.clone());
    pending_apply_times.insert(revision.clone(), initial_sent_at);
    pending_frame_times.insert(revision, initial_sent_at);
    while !stopping.load(Ordering::Acquire) {
        match updates_rx.recv_timeout(READ_TIMEOUT) {
            Ok(update) => {
                if let Some(revision) = &update.revision {
                    pending_revisions.push_back(revision.clone());
                }
                let sent_at = std::time::Instant::now();
                if websocket.send(update.frame.clone()).is_err() {
                    break;
                }
                let _ = websocket.flush();
                if let Some(revision) = update.revision.as_ref() {
                    if update.is_delta {
                        pending_delta_revisions.insert(revision.clone());
                    } else {
                        pending_delta_revisions.remove(revision);
                    }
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
                    if program_delta_v1 {
                        let baseline = state.lock().ok().and_then(|shared| {
                            shared
                                .portable_baselines
                                .get(&target)
                                .map(|baseline| (baseline.revision, baseline.encoded.clone()))
                        });
                        let Some((revision, program)) = baseline else {
                            break;
                        };
                        if send(
                            &mut websocket,
                            &ServerMessage::PortableBaseline { revision, program },
                        )
                        .is_err()
                        {
                            break;
                        }
                        continue;
                    }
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
                    let Ok(update) = encode_snapshot(&module) else {
                        break;
                    };
                    remember_snapshot_size(&state, target, &revision, update.frame.len());
                    pending_delta_revisions.remove(&revision);
                    let sent_at = Instant::now();
                    if websocket.send(update.frame.clone()).is_err() {
                        break;
                    }
                    pending_revisions.retain(|pending| pending != &revision);
                    pending_revisions.push_back(revision.clone());
                    pending_apply_times.insert(revision.clone(), sent_at);
                    pending_frame_times.insert(revision.clone(), sent_at);
                }
                Ok(ClientMessage::OpenInEditor { file, line, column }) => {
                    if !file.is_empty() && line > 0 && column > 0 {
                        let _ = editor_requests.send(EditorRequest { file, line, column });
                    }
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

fn remember_snapshot_size(
    state: &Mutex<SharedState>,
    target: TargetPlatform,
    revision: &str,
    size: usize,
) {
    if let Ok(mut state) = state.lock()
        && let Some(published) = state.modules.get_mut(&target)
        && published.module.revision == revision
    {
        published.full_frame_len = Some(size);
    }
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
