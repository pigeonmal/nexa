use crate::ServerMessage;
use nexa_dev_ir::{DevDelta, DevProgram};
use serde::Serialize;

const MAX_FRAME_SIZE: usize = 32 * 1024 * 1024;

#[repr(u8)]
enum ProgramFrameKind {
    Snapshot = 1,
    Delta = 2,
}

pub(super) fn render_tags(source: &str) -> String {
    source
        .replace(
            "__NEXA_WIRE_SNAPSHOT__",
            &(ProgramFrameKind::Snapshot as u8).to_string(),
        )
        .replace(
            "__NEXA_WIRE_DELTA__",
            &(ProgramFrameKind::Delta as u8).to_string(),
        )
}

fn encode(kind: ProgramFrameKind, payload: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut frame = vec![kind as u8];
    payload
        .serialize(&mut rmp_serde::Serializer::new(&mut frame).with_struct_map())
        .map_err(|error| error.to_string())?;
    if frame.len() > MAX_FRAME_SIZE {
        return Err("Nexa development program frame exceeds 32 MiB".to_owned());
    }
    Ok(frame)
}

/// Encode a snapshot without cloning the compiler's program.
pub fn encode_snapshot(program: &DevProgram) -> Result<Vec<u8>, String> {
    encode(ProgramFrameKind::Snapshot, program)
}

/// Encode a program update as a binary WebSocket message. Control messages
/// have no binary representation.
pub fn encode_program_frame(message: &ServerMessage) -> Result<Option<Vec<u8>>, String> {
    match message {
        ServerMessage::FullModule { module, .. } => encode_snapshot(module).map(Some),
        ServerMessage::Patch { patch } => encode(ProgramFrameKind::Delta, patch).map(Some),
        _ => Ok(None),
    }
}

/// Decode a binary program update. The Rust client uses the same typed IR as
/// the publisher so tests can validate the payload without going through JSON.
pub fn decode_program_frame(frame: &[u8]) -> Result<ServerMessage, String> {
    if frame.len() > MAX_FRAME_SIZE {
        return Err("Nexa development program frame exceeds 32 MiB".to_owned());
    }
    let (&kind, payload) = frame.split_first().ok_or("empty program frame")?;
    let mut decoder = rmp_serde::Deserializer::new(std::io::Cursor::new(payload));
    decoder.set_max_depth(256);
    let message = if kind == ProgramFrameKind::Snapshot as u8 {
        let module: DevProgram =
            serde::Deserialize::deserialize(&mut decoder).map_err(|error| error.to_string())?;
        ServerMessage::FullModule {
            revision: module.revision.clone(),
            module: Box::new(module),
        }
    } else if kind == ProgramFrameKind::Delta as u8 {
        let patch: DevDelta =
            serde::Deserialize::deserialize(&mut decoder).map_err(|error| error.to_string())?;
        ServerMessage::Patch {
            patch: Box::new(patch),
        }
    } else {
        return Err(format!("unknown program frame type {kind}"));
    };
    if decoder.position() != payload.len() as u64 {
        return Err("unexpected trailing data in program frame".to_owned());
    }
    Ok(message)
}
