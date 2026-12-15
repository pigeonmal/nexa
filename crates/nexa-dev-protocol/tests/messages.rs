use nexa_dev_protocol::{
    ClientMessage, Diagnostic, PROTOCOL_VERSION, ServerMessage, Severity, TargetPlatform,
    decode_client, decode_program_frame, decode_server, encode_client, encode_program_frame,
    encode_server,
};

#[test]
fn client_hello_round_trips_with_the_session_token() {
    let message = ClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        session_token: "ephemeral-session-secret".to_owned(),
        target: TargetPlatform::Ios,
        capabilities: None,
        update_formats: vec![],
    };

    let frame = encode_client(&message).expect("client message should serialize");
    assert!(
        !frame.contains("dev_ir_format_version"),
        "hello must not carry the removed Dev IR handshake field: {frame}"
    );
    let decoded = decode_client(&frame).expect("client message should deserialize");

    assert_eq!(decoded, message);
}

#[test]
fn client_hello_with_host_capabilities_round_trips() {
    let message = ClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        session_token: "ephemeral-session-secret".to_owned(),
        target: TargetPlatform::Android,
        capabilities: Some(nexa_dev_protocol::NativeHostCapabilities {
            protocol_version: PROTOCOL_VERSION,
            target: TargetPlatform::Android,
            plugins: vec!["dev.nexa.storage".to_owned()],
            background_tasks: vec!["sync".to_owned()],
            assets_hash: "hash123".to_owned(),
            rebuild_required: false,
        }),
        update_formats: vec![nexa_dev_protocol::UpdateFormat::ProgramDeltaV1],
    };

    let frame = encode_client(&message).expect("client message should serialize");
    let decoded = decode_client(&frame).expect("client message should deserialize");

    assert_eq!(decoded, message);
}

#[test]
fn hello_without_update_formats_remains_decodable_and_legacy_field_is_tolerated() {
    // A pre-v18 portable client may still send `dev_ir_format_version`; the
    // decoder ignores the unknown field instead of failing the handshake.
    let legacy = format!(
        r#"{{"type":"hello","payload":{{"protocol_version":{PROTOCOL_VERSION},"dev_ir_format_version":99,"session_token":"token","target":"ios"}}}}"#
    );
    let decoded = decode_client(&legacy).expect("legacy hello decodes");
    assert!(
        matches!(decoded, ClientMessage::Hello { update_formats, .. } if update_formats.is_empty())
    );
}

#[test]
fn welcome_does_not_carry_dev_ir_format_version() {
    let message = ServerMessage::Welcome {
        protocol_version: PROTOCOL_VERSION,
        revision: "7".to_owned(),
        update_format: Some(nexa_dev_protocol::UpdateFormat::ProgramDeltaV1),
    };
    let frame = encode_server(&message).expect("welcome should serialize");
    assert!(
        !frame.contains("dev_ir_format_version"),
        "welcome must not carry the removed Dev IR handshake field: {frame}"
    );
    let decoded = decode_server(&frame).expect("welcome should deserialize");
    assert_eq!(encode_server(&decoded).expect("re-encode welcome"), frame);
}

#[test]
fn program_delta_wire_frame_round_trips_and_rejects_malformed_payload() {
    let delta = nexa_program::ProgramDelta {
        base_revision: 4,
        next_revision: 5,
        functions: Default::default(),
        templates: Default::default(),
        declarations: Default::default(),
        state_schema: Default::default(),
        resources: Default::default(),
        required_capabilities: Default::default(),
        types_and_constants: None,
    };
    let message = ServerMessage::ProgramDelta {
        delta: Box::new(delta.clone()),
    };
    let frame = encode_program_frame(&message)
        .expect("encode")
        .expect("binary frame");
    assert!(frame.starts_with(b"NXPD"));
    assert!(
        matches!(decode_program_frame(&frame).expect("decode"), ServerMessage::ProgramDelta { delta: got } if *got == delta)
    );
    let mut malformed = frame;
    malformed[4] = 99;
    assert!(decode_program_frame(&malformed).is_err());
}

#[test]
fn portable_baseline_frame_round_trips_and_checks_length() {
    let message = ServerMessage::PortableBaseline {
        revision: 42,
        program: vec![1, 2, 3, 4],
    };
    let frame = encode_program_frame(&message)
        .expect("encode portable baseline")
        .expect("binary baseline frame");
    assert!(frame.starts_with(b"NXPF"));
    assert!(matches!(
        decode_program_frame(&frame).expect("decode portable baseline"),
        ServerMessage::PortableBaseline { revision: 42, program } if program == [1, 2, 3, 4]
    ));
    let mut malformed = frame;
    malformed[12] = 5;
    assert!(
        decode_program_frame(&malformed)
            .expect_err("length mismatch rejected")
            .contains("length does not match")
    );

    let mut overflowing_length = b"NXPF".to_vec();
    overflowing_length.extend_from_slice(&0u64.to_le_bytes());
    overflowing_length.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_program_frame(&overflowing_length).is_err());
}

#[test]
fn legacy_dev_ir_frames_are_rejected_cleanly() {
    // Former snapshot (kind 1) and delta (kind 2) binary frames, empty
    // frames, and the former JSON message types must all fail decoding
    // without panicking.
    assert!(decode_program_frame(&[1, 0xc0]).is_err());
    assert!(decode_program_frame(&[2, 0xc0]).is_err());
    assert!(decode_program_frame(&[]).is_err());
    assert!(decode_program_frame(b"garbage").is_err());
    assert!(decode_server(r#"{"type":"full_module","payload":{"revision":"r1"}}"#).is_err());
    assert!(decode_server(r#"{"type":"delta","payload":{"revision":"r2"}}"#).is_err());
}

#[test]
fn diagnostics_preserve_file_position_and_severity() {
    let message = ServerMessage::Diagnostics {
        diagnostics: vec![Diagnostic {
            severity: Severity::Error,
            file: "App.nx".to_owned(),
            line: 12,
            column: 7,
            message:
                "UnsupportedPortableConstruct: app/body: unsupported collection transform: sortedBy"
                    .to_owned(),
        }],
    };

    let frame = encode_server(&message).expect("diagnostics should serialize");
    let decoded = decode_server(&frame).expect("diagnostics should deserialize");

    assert_eq!(encode_server(&decoded).expect("re-encode message"), frame);
}

#[test]
fn editor_open_requests_preserve_source_position() {
    let message = ClientMessage::OpenInEditor {
        file: "/work/nexa/App.nx".to_owned(),
        line: 12,
        column: 7,
    };
    let frame = encode_client(&message).expect("editor request should serialize");
    let decoded = decode_client(&frame).expect("editor request should deserialize");

    assert_eq!(decoded, message);
}

#[test]
fn performance_overlay_toggle_round_trips() {
    let message = ServerMessage::PerformanceOverlay { enabled: true };
    let frame = encode_server(&message).expect("performance overlay should serialize");
    let decoded = decode_server(&frame).expect("performance overlay should deserialize");
    assert_eq!(
        encode_server(&decoded).expect("re-encode performance overlay"),
        frame
    );
}

#[test]
fn runtime_trace_toggle_round_trips() {
    let message = ServerMessage::RuntimeTrace { enabled: true };
    let frame = encode_server(&message).expect("runtime trace should serialize");
    let decoded = decode_server(&frame).expect("runtime trace should deserialize");
    assert_eq!(
        encode_server(&decoded).expect("re-encode runtime trace"),
        frame
    );
}

#[test]
fn frame_fence_and_presented_messages_round_trip() {
    let fence_msg = ServerMessage::FrameFence { enabled: true };
    let fence_frame = encode_server(&fence_msg).expect("frame fence should serialize");
    let decoded_fence = decode_server(&fence_frame).expect("frame fence should deserialize");
    assert_eq!(
        encode_server(&decoded_fence).expect("re-encode frame fence"),
        fence_frame
    );

    let presented_msg = ClientMessage::FramePresented {
        revision: "rev-42".to_owned(),
        frame_id: 1001,
    };
    let presented_frame = encode_client(&presented_msg).expect("frame presented should serialize");
    let decoded_presented =
        decode_client(&presented_frame).expect("frame presented should deserialize");
    assert_eq!(decoded_presented, presented_msg);
}

#[test]
fn unknown_or_malformed_messages_are_rejected() {
    assert!(decode_client(r#"{"type":"patch","payload":{}}"#).is_err());
    assert!(decode_server(r#"{"type":"full_module","payload":{"revision":1}}"#).is_err());
}
