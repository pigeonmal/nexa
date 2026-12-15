use crate::ServerMessage;
use nexa_program::ProgramDelta;

const MAX_FRAME_SIZE: usize = 32 * 1024 * 1024;
const PORTABLE_BASELINE_MAGIC: &[u8; 4] = b"NXPF";

/// Encode a program update as a binary WebSocket message. Control messages
/// have no binary representation.
pub fn encode_program_frame(message: &ServerMessage) -> Result<Option<Vec<u8>>, String> {
    match message {
        ServerMessage::ProgramDelta { delta } => {
            delta.encode().map(Some).map_err(|error| error.to_string())
        }
        ServerMessage::PortableBaseline { revision, program } => {
            let frame_len = 16usize
                .checked_add(program.len())
                .ok_or_else(|| "portable baseline frame length overflow".to_owned())?;
            if frame_len > MAX_FRAME_SIZE || program.len() > u32::MAX as usize {
                return Err("Nexa portable baseline frame exceeds 32 MiB".to_owned());
            }
            let mut frame = Vec::with_capacity(frame_len);
            frame.extend_from_slice(PORTABLE_BASELINE_MAGIC);
            frame.extend_from_slice(&revision.to_le_bytes());
            frame.extend_from_slice(&(program.len() as u32).to_le_bytes());
            frame.extend_from_slice(program);
            Ok(Some(frame))
        }
        _ => Ok(None),
    }
}

/// Decode a binary program update. Only portable frames (NXPD deltas and
/// NXPF baselines) are valid; legacy Dev IR frames and any other payload are
/// rejected cleanly instead of being interpreted.
pub fn decode_program_frame(frame: &[u8]) -> Result<ServerMessage, String> {
    if frame.len() > MAX_FRAME_SIZE {
        return Err("Nexa development program frame exceeds 32 MiB".to_owned());
    }
    if frame.starts_with(b"NXPD") {
        return ProgramDelta::decode(frame)
            .map(|delta| ServerMessage::ProgramDelta {
                delta: Box::new(delta),
            })
            .map_err(|error| error.to_string());
    }
    if frame.starts_with(PORTABLE_BASELINE_MAGIC) {
        if frame.len() < 16 {
            return Err("truncated Nexa portable baseline frame".to_owned());
        }
        let revision = u64::from_le_bytes(
            frame[4..12]
                .try_into()
                .map_err(|_| "truncated Nexa portable baseline revision")?,
        );
        let payload_len = u32::from_le_bytes(
            frame[12..16]
                .try_into()
                .map_err(|_| "truncated Nexa portable baseline length")?,
        ) as usize;
        let expected_len = 16usize
            .checked_add(payload_len)
            .ok_or_else(|| "Nexa portable baseline length overflow".to_owned())?;
        if frame.len() != expected_len {
            return Err("Nexa portable baseline length does not match frame".to_owned());
        }
        return Ok(ServerMessage::PortableBaseline {
            revision,
            program: frame[16..].to_vec(),
        });
    }
    let kind = frame.first().copied();
    Err(match kind {
        Some(kind) => format!("unknown program frame type {kind}"),
        None => "empty program frame".to_owned(),
    })
}
