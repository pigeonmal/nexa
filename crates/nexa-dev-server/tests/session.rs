use std::{
    net::TcpStream,
    thread,
    time::{Duration, Instant},
};

use nexa_dev_protocol::{
    ClientMessage, Diagnostic, PROGRAM_DELTA_V1, PROTOCOL_VERSION, ServerMessage, Severity,
    TargetPlatform, UpdateFormat, decode_program_frame, decode_server, encode_client,
};
use nexa_dev_server::DevServer;
use tungstenite::{ClientRequestBuilder, Message, WebSocket, client};

const ANDROID: TargetPlatform = TargetPlatform::Android;
const IOS: TargetPlatform = TargetPlatform::Ios;

fn portable() -> nexa_program::PortableProgram {
    nexa_program::PortableProgram::decode(include_bytes!(
        "../../../runtime/android/portable/build-fixture/app/src/androidTest/assets/portable-counter.nxb"
    ))
    .expect("decode portable test baseline")
}

fn bind_with_baseline(target: TargetPlatform, revision: u64) -> DevServer {
    let server = DevServer::bind([target]).expect("bind dev server");
    server
        .publish_portable_baseline(target, revision, portable(), Default::default())
        .expect("install portable baseline");
    server
}

fn empty_delta(base_revision: u64, next_revision: u64) -> nexa_program::ProgramDelta {
    let required_capabilities: std::collections::BTreeSet<_> = portable()
        .capabilities
        .iter()
        .map(|capability| capability.id)
        .collect();
    nexa_program::ProgramDelta {
        base_revision,
        next_revision,
        functions: Default::default(),
        templates: Default::default(),
        declarations: Default::default(),
        state_schema: Default::default(),
        resources: Default::default(),
        required_capabilities,
        types_and_constants: None,
    }
}

fn websocket(server: &DevServer) -> WebSocket<TcpStream> {
    let stream = TcpStream::connect(server.address()).expect("connect to loopback dev server");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set test client timeout");
    let uri = format!("ws://{}/", server.address())
        .parse()
        .expect("parse websocket uri");
    let (websocket, _) =
        client(ClientRequestBuilder::new(uri), stream).expect("complete websocket handshake");
    websocket
}

fn send_hello(websocket: &mut WebSocket<TcpStream>, hello: &ClientMessage) {
    websocket
        .send(Message::Text(
            encode_client(hello).expect("encode hello").into(),
        ))
        .expect("send hello");
}

fn hello(
    server: &DevServer,
    token: &str,
    target: TargetPlatform,
    update_formats: Vec<UpdateFormat>,
) -> ClientMessage {
    let _ = server;
    ClientMessage::Hello {
        protocol_version: PROTOCOL_VERSION,
        session_token: token.to_owned(),
        target,
        capabilities: None,
        update_formats,
    }
}

fn connect_typed(server: &DevServer, target: TargetPlatform) -> WebSocket<TcpStream> {
    let mut websocket = websocket(server);
    send_hello(
        &mut websocket,
        &hello(
            server,
            server.session_token(),
            target,
            vec![UpdateFormat::ProgramDeltaV1],
        ),
    );
    websocket
}

fn connect_legacy(server: &DevServer, target: TargetPlatform) -> WebSocket<TcpStream> {
    let mut websocket = websocket(server);
    send_hello(
        &mut websocket,
        &hello(server, server.session_token(), target, vec![]),
    );
    websocket
}

fn read_server_message(websocket: &mut WebSocket<TcpStream>) -> ServerMessage {
    match websocket.read().expect("read server frame") {
        Message::Text(text) => decode_server(text.as_str()).expect("decode server frame"),
        Message::Binary(bytes) => decode_program_frame(&bytes).expect("decode program frame"),
        message => panic!("unexpected server frame: {message:?}"),
    }
}

fn expect_welcome_and_baseline(websocket: &mut WebSocket<TcpStream>, revision: u64) -> Vec<u8> {
    assert!(matches!(
        read_server_message(websocket),
        ServerMessage::Welcome {
            revision: welcome_revision,
            update_format: Some(UpdateFormat::ProgramDeltaV1),
            ..
        } if welcome_revision == revision.to_string()
    ));
    match read_server_message(websocket) {
        ServerMessage::PortableBaseline {
            revision: baseline_revision,
            program,
        } if baseline_revision == revision => program,
        message => panic!("expected portable baseline {revision}, got {message:?}"),
    }
}

fn request_resync(websocket: &mut WebSocket<TcpStream>) {
    websocket
        .send(Message::Text(
            encode_client(&ClientMessage::RequestFullModule)
                .expect("encode resync")
                .into(),
        ))
        .expect("request portable resync");
}

#[test]
fn bind_requires_at_least_one_session_and_rejects_duplicate_targets() {
    assert!(DevServer::bind([]).is_err());
    assert!(DevServer::bind([IOS, IOS]).is_err());
}

#[test]
fn server_binds_only_loopback_and_authenticates_with_ephemeral_token() {
    let server = DevServer::bind([IOS, ANDROID]).expect("bind dev server");
    assert!(server.address().ip().is_loopback());
    assert_eq!(server.session_token().len(), 32);

    let mut client = websocket(&server);
    send_hello(
        &mut client,
        &hello(
            &server,
            "wrong-token",
            ANDROID,
            vec![UpdateFormat::ProgramDeltaV1],
        ),
    );
    assert!(
        matches!(client.read(), Ok(Message::Close(_)) | Err(_)),
        "unauthorized runtime must be disconnected during handshake"
    );

    server
        .publish_portable_baseline(ANDROID, 10, portable(), Default::default())
        .expect("publishing a baseline remains valid");
    client
        .get_mut()
        .set_read_timeout(Some(Duration::from_millis(150)))
        .expect("set timeout");
    thread::sleep(Duration::from_millis(200));
    assert!(
        client.read().is_err(),
        "unauthorized runtime must not receive updates"
    );
}

#[test]
fn authenticated_typed_client_receives_baseline_and_diagnostics_keep_last_good() {
    let server = bind_with_baseline(ANDROID, 10);
    let encoded = portable().encode().expect("encode baseline");
    let mut client = connect_typed(&server, ANDROID);
    let program = expect_welcome_and_baseline(&mut client, 10);
    assert_eq!(program, encoded);

    server
        .publish_diagnostics(
            ANDROID,
            vec![Diagnostic {
                severity: Severity::Error,
                file: "App.nx".to_owned(),
                line: 4,
                column: 8,
                message: "unexpected token".to_owned(),
            }],
        )
        .expect("publish diagnostics");
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::Diagnostics { diagnostics } if diagnostics.len() == 1
    ));

    request_resync(&mut client);
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::PortableBaseline { revision: 10, program } if program == encoded
    ));
}

#[test]
fn typed_program_delta_preserves_sequence_token_and_resyncs() {
    let server = bind_with_baseline(ANDROID, 10);
    let encoded = portable().encode().expect("encode baseline");
    let mut typed = connect_typed(&server, ANDROID);
    let _ = expect_welcome_and_baseline(&mut typed, 10);

    server
        .publish_program_delta(ANDROID, empty_delta(10, 11))
        .expect("typed publish");
    assert!(
        matches!(read_server_message(&mut typed), ServerMessage::ProgramDelta { delta } if delta.base_revision == 10 && delta.next_revision == 11)
    );
    assert!(
        server
            .publish_program_delta(ANDROID, empty_delta(10, 11))
            .unwrap_err()
            .contains("BaseMismatch")
    );

    request_resync(&mut typed);
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::PortableBaseline { revision: 11, program } if program == encoded
    ));
}

#[test]
fn failed_portable_edits_keep_retained_baseline_and_previous_generation_usable() {
    let server = bind_with_baseline(ANDROID, 10);
    let encoded = portable().encode().expect("encode portable baseline");
    // A rejected baseline replacement must not clear the retained one.
    let invalid_declarations = std::collections::BTreeMap::from([(
        nexa_program::DeclarationId(1),
        nexa_program::Declaration::Template(nexa_program::TemplateId(u32::MAX)),
    )]);
    assert!(
        server
            .publish_portable_baseline(ANDROID, 11, portable(), invalid_declarations)
            .is_err()
    );

    let mut typed = connect_typed(&server, ANDROID);
    let program = expect_welcome_and_baseline(&mut typed, 10);
    assert_eq!(program, encoded);

    // A source edit that fails compilation only publishes a diagnostic; the
    // retained generation and baseline stay active.
    server
        .publish_diagnostics(
            ANDROID,
            vec![Diagnostic {
                severity: Severity::Error,
                file: "App.nx".to_owned(),
                line: 3,
                column: 1,
                message: "expected `}`".to_owned(),
            }],
        )
        .expect("publish compiler error");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::Diagnostics { diagnostics } if diagnostics.len() == 1
    ));

    // A delta against a stale base is rejected without advancing anything.
    let error = server
        .publish_program_delta(ANDROID, empty_delta(9, 10))
        .expect_err("stale base must be rejected");
    assert!(error.contains("BaseMismatch"), "{error}");
    request_resync(&mut typed);
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::PortableBaseline { revision: 10, program } if program == encoded
    ));

    // The valid delta advances the retained baseline.
    server
        .publish_program_delta(ANDROID, empty_delta(10, 11))
        .expect("apply valid delta");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::ProgramDelta { delta } if delta.base_revision == 10 && delta.next_revision == 11
    ));
    // Replaying the old base after commit is also rejected, and the committed
    // generation remains available for resync.
    let error = server
        .publish_program_delta(ANDROID, empty_delta(10, 11))
        .expect_err("replayed base must be rejected");
    assert!(error.contains("BaseMismatch"), "{error}");
    request_resync(&mut typed);
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::PortableBaseline { revision: 11, program } if program == encoded
    ));
}

#[test]
fn typed_client_without_portable_baseline_is_rejected_before_negotiation() {
    let server = DevServer::bind([IOS]).expect("bind dev server");
    let mut typed = connect_typed(&server, IOS);
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::RebuildRequired { reason } if reason.contains("No portable baseline")
    ));
}

#[test]
fn legacy_hello_without_program_delta_v1_is_rejected_cleanly() {
    let server = bind_with_baseline(ANDROID, 10);
    let mut legacy = connect_legacy(&server, ANDROID);
    assert!(matches!(
        read_server_message(&mut legacy),
        ServerMessage::RebuildRequired { reason } if reason.contains(PROGRAM_DELTA_V1)
    ));
}

#[test]
fn hello_still_carrying_dev_ir_format_version_is_tolerated_during_transition() {
    let server = bind_with_baseline(ANDROID, 10);
    let mut client = websocket(&server);
    let raw_hello = format!(
        r#"{{"type":"hello","payload":{{"protocol_version":{PROTOCOL_VERSION},"dev_ir_format_version":99,"session_token":"{}","target":"android","update_formats":["program_delta_v1"]}}}}"#,
        server.session_token()
    );
    client
        .send(Message::Text(raw_hello.into()))
        .expect("send raw hello");
    let _ = expect_welcome_and_baseline(&mut client, 10);
}

#[test]
fn unsupported_portable_construct_publishes_diagnostic_and_keeps_session_intact() {
    let server = bind_with_baseline(ANDROID, 10);
    let encoded = portable().encode().expect("encode baseline");
    let mut typed = connect_typed(&server, ANDROID);
    let _ = expect_welcome_and_baseline(&mut typed, 10);

    server
        .publish_diagnostics(
            ANDROID,
            vec![Diagnostic {
                severity: Severity::Error,
                file: "App.nx".to_owned(),
                line: 1,
                column: 1,
                message: "UnsupportedPortableConstruct: app/body/button: unsupported collection transform sortedBy: no sort opcode"
                    .to_owned(),
            }],
        )
        .expect("publish unsupported-construct diagnostic");
    match read_server_message(&mut typed) {
        ServerMessage::Diagnostics { diagnostics } => {
            assert_eq!(diagnostics.len(), 1);
            assert!(
                diagnostics[0]
                    .message
                    .starts_with("UnsupportedPortableConstruct"),
                "diagnostic must name the rejected construct: {}",
                diagnostics[0].message
            );
            assert!(diagnostics[0].message.contains("sortedBy"));
        }
        message => panic!("expected diagnostics frame, got {message:?}"),
    }

    // No legacy frame intervenes and the retained baseline still resyncs:
    // the session and last-good portable program are intact.
    request_resync(&mut typed);
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::PortableBaseline { revision: 10, program } if program == encoded
    ));
    assert!(
        server
            .has_portable_baseline(ANDROID)
            .expect("baseline query")
    );
}

#[test]
fn typed_rebuild_signal_closes_session_and_drops_baseline() {
    let server = bind_with_baseline(ANDROID, 10);
    let mut typed = connect_typed(&server, ANDROID);
    let _ = expect_welcome_and_baseline(&mut typed, 10);
    assert!(
        server
            .has_program_delta_client(ANDROID)
            .expect("query typed host")
    );

    server
        .require_program_delta_rebuild(ANDROID, "portable subset changed; rebuild required")
        .expect("request a fresh host");
    assert!(matches!(
        read_server_message(&mut typed),
        ServerMessage::RebuildRequired { reason }
            if reason.contains("portable subset changed")
    ));
    assert!(
        !server
            .has_program_delta_client(ANDROID)
            .expect("query after forced disconnect")
    );
    assert!(
        !server
            .has_portable_baseline(ANDROID)
            .expect("baseline dropped")
    );
    drop(typed);

    let mut reconnected = connect_typed(&server, ANDROID);
    assert!(matches!(
        read_server_message(&mut reconnected),
        ServerMessage::RebuildRequired { reason } if reason.contains("No portable baseline")
    ));
}

#[test]
fn initial_frame_fence_precedes_the_baseline_it_guards() {
    let server = bind_with_baseline(IOS, 10);
    server.set_frame_fence(true);
    let mut client = connect_typed(&server, IOS);

    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::Welcome { revision, .. } if revision == "10"
    ));
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::FrameFence { enabled: true }
    ));
    assert!(matches!(
        read_server_message(&mut client),
        ServerMessage::PortableBaseline { revision: 10, .. }
    ));
}

#[test]
fn authenticated_runtime_can_request_host_editor_navigation() {
    let server = bind_with_baseline(IOS, 10);
    let mut client = connect_typed(&server, IOS);
    let _ = expect_welcome_and_baseline(&mut client, 10);

    client
        .send(Message::Text(
            encode_client(&ClientMessage::OpenInEditor {
                file: "/work/nexa/App.nx".to_owned(),
                line: 12,
                column: 7,
            })
            .expect("encode editor request")
            .into(),
        ))
        .expect("send editor request");

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        if let Some(request) = server.try_recv_editor_request() {
            assert_eq!(request.file, "/work/nexa/App.nx");
            assert_eq!(request.line, 12);
            assert_eq!(request.column, 7);
            break;
        }
        assert!(Instant::now() < deadline, "editor request should arrive");
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn one_program_delta_reaches_multiple_same_platform_runtimes() {
    let server = bind_with_baseline(IOS, 10);
    let mut first = connect_typed(&server, IOS);
    let mut second = connect_typed(&server, IOS);
    let _ = expect_welcome_and_baseline(&mut first, 10);
    let _ = expect_welcome_and_baseline(&mut second, 10);

    server
        .publish_program_delta(IOS, empty_delta(10, 11))
        .expect("publish typed update");

    for client in [&mut first, &mut second] {
        assert!(matches!(
            read_server_message(client),
            ServerMessage::ProgramDelta { delta } if delta.base_revision == 10 && delta.next_revision == 11
        ));
    }
}

#[test]
fn publish_baseline_without_connected_runtime_is_retained_for_reconnect() {
    let server = DevServer::bind([ANDROID]).expect("bind dev server");
    server
        .publish_portable_baseline(ANDROID, 10, portable(), Default::default())
        .expect("install baseline without a client");

    let mut client = connect_typed(&server, ANDROID);
    let _ = expect_welcome_and_baseline(&mut client, 10);
}

#[test]
fn hot_restart_reaches_each_authenticated_runtime() {
    let server = bind_with_baseline(IOS, 10);
    let mut ios = connect_typed(&server, IOS);
    let _ = expect_welcome_and_baseline(&mut ios, 10);

    server.publish_restart("keyboard shortcut");

    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::Restart { reason } if reason == "keyboard shortcut"
    ));
}

#[test]
fn performance_overlay_and_runtime_trace_toggles_reach_each_authenticated_runtime() {
    let server = bind_with_baseline(IOS, 10);
    let mut ios = connect_typed(&server, IOS);
    let _ = expect_welcome_and_baseline(&mut ios, 10);

    server.set_performance_overlay(true);
    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::PerformanceOverlay { enabled: true }
    ));

    server.set_runtime_trace(true);
    assert!(matches!(
        read_server_message(&mut ios),
        ServerMessage::RuntimeTrace { enabled: true }
    ));
}

#[test]
fn incompatible_host_protocol_version_fails_explicitly_with_rebuild_required() {
    let server = bind_with_baseline(IOS, 10);
    let mut client = websocket(&server);
    send_hello(
        &mut client,
        &ClientMessage::Hello {
            protocol_version: PROTOCOL_VERSION.saturating_sub(1),
            session_token: server.session_token().to_owned(),
            target: IOS,
            capabilities: None,
            update_formats: vec![UpdateFormat::ProgramDeltaV1],
        },
    );

    let response = read_server_message(&mut client);
    assert!(
        matches!(&response, ServerMessage::RebuildRequired { reason } if reason.contains("Rebuild the dev host")),
        "expected explicit RebuildRequired error for protocol mismatch, got {response:?}"
    );
}
