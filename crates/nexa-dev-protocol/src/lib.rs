//! Versioned messages exchanged by Nexa's development server and native
//! development runtimes. This protocol is not linked into release app hosts.
//!
//! Portable clients advertise `program_delta_v1` and receive the standalone
//! NXPF portable baseline / NXPD `ProgramDelta` binary frames. The legacy
//! Dev IR frames (`full_module` / `delta`) and the `dev_ir_format_version`
//! handshake field were removed in protocol v18; decoders ignore the field
//! when present so an older portable client can still be diagnosed cleanly.

use serde::{Deserialize, Serialize};

mod program_frame;
pub use program_frame::{decode_program_frame, encode_program_frame, encode_validated_baseline};

pub const PROTOCOL_VERSION: u16 = 18;

pub const PROGRAM_DELTA_V1: &str = "program_delta_v1";

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetPlatform {
    Ios,
    Android,
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateFormat {
    ProgramDeltaV1,
}

/// Native host capabilities fingerprint exchanged during handshake and rebuild detection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativeHostCapabilities {
    pub protocol_version: u16,
    pub target: TargetPlatform,
    #[serde(default)]
    pub plugins: Vec<String>,
    #[serde(default)]
    pub background_tasks: Vec<String>,
    #[serde(default)]
    pub assets_hash: String,
    #[serde(default)]
    pub rebuild_required: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum ClientMessage {
    Hello {
        protocol_version: u16,
        session_token: String,
        target: TargetPlatform,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        capabilities: Option<NativeHostCapabilities>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        update_formats: Vec<UpdateFormat>,
    },
    Acknowledge {
        revision: String,
    },
    RequestFullModule,
    OpenInEditor {
        file: String,
        line: u32,
        column: u32,
    },
    /// Test-only render fence: the native host produced a frame for `revision`.
    ///
    /// This is distinct from `Acknowledge`, which only proves that the module
    /// was committed. Harnesses wait for this frame before capturing pixels.
    FramePresented {
        revision: String,
        frame_id: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload", rename_all = "snake_case")]
pub enum ServerMessage {
    Welcome {
        protocol_version: u16,
        revision: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        update_format: Option<UpdateFormat>,
    },
    #[serde(skip)]
    ProgramDelta {
        delta: Box<nexa_program::ProgramDelta>,
    },
    /// Full portable baseline for clients that explicitly negotiated
    /// `program_delta_v1`. `program` is the canonical encoded `.nxb` payload.
    PortableBaseline {
        revision: u64,
        program: Vec<u8>,
    },
    Diagnostics {
        diagnostics: Vec<Diagnostic>,
    },
    Reload {
        revision: String,
    },
    Restart {
        reason: String,
    },
    RebuildRequired {
        reason: String,
    },
    PerformanceOverlay {
        enabled: bool,
    },
    RuntimeTrace {
        enabled: bool,
    },
    /// Opt-in render-fence reporting for UI and screenshot harnesses.
    FrameFence {
        enabled: bool,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

/// A source location the connected app asks the host editor to open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorRequest {
    pub file: String,
    pub line: u32,
    pub column: u32,
}

/// Encode a client message as one JSON WebSocket text frame.
pub fn encode_client(message: &ClientMessage) -> Result<String, serde_json::Error> {
    serde_json::to_string(message)
}

/// Decode one JSON WebSocket text frame from a native development runtime.
pub fn decode_client(frame: &str) -> Result<ClientMessage, serde_json::Error> {
    serde_json::from_str(frame)
}

/// Encode a server message as one JSON WebSocket text frame.
pub fn encode_server(message: &ServerMessage) -> Result<String, serde_json::Error> {
    serde_json::to_string(message)
}

/// Decode one JSON WebSocket text frame from the Nexa development server.
pub fn decode_server(frame: &str) -> Result<ServerMessage, serde_json::Error> {
    serde_json::from_str(frame)
}
