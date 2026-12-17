import SwiftUI

/// Development root for hosts that link NexaRuntimeFFI and ship the portable
/// renderer. Portable selection is the only path: the connection negotiates
/// `program_delta_v1` (NXPF baseline + NXPD deltas) and mounts the typed
/// session. When the server does not negotiate it, or the program is outside
/// the portable subset, this root renders only a diagnostic carrying the
/// fallback reason. There is no secondary runtime to fall back to.
@MainActor
struct NexaPortableDevRuntimeRoot: View {
    @StateObject private var connection: NexaPortableDevConnection

    init(
        serverURL: String,
        sessionToken: String,
        protocolVersion: Int
    ) {
        _connection = StateObject(wrappedValue: NexaPortableDevConnection(
            serverURL: serverURL,
            sessionToken: sessionToken,
            protocolVersion: protocolVersion
        ))
    }

    var body: some View {
        NexaPortableDevRuntimeRootContent(
            connection: connection,
            receiver: connection.receiver
        )
    }
}

/// The connection owns the socket loop; the receiver owns NXPF/NXPD
/// transactions. Both are `ObservableObject`s (the OTA session's Combine
/// pipeline), observed separately so a staged baseline, a confirmed delta,
/// or a failure message invalidates exactly this content.
@MainActor
private struct NexaPortableDevRuntimeRootContent: View {
    @ObservedObject var connection: NexaPortableDevConnection
    @ObservedObject var receiver: NexaPortableDevProgramReceiver

    var body: some View {
        Group {
            if let fallback = connection.fallbackReason {
                VStack(spacing: 12) {
                    ProgressView()
                    notice(fallback.message)
                    Text(connection.statusMessage)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let session = receiver.presentedSession,
               let generation = session.state.mountedProgram?.generation {
                NexaPortableRuntimeHost(session: session)
                    .task(id: generation) {
                        guard receiver.hasPendingLiveActivation else { return }
                        await Task.yield()
                        guard !Task.isCancelled,
                              receiver.presentedSession === session,
                              session.state.mountedProgram?.generation == generation,
                              receiver.hasPendingLiveActivation else { return }
                        _ = await connection.confirmMountedCandidate()
                    }
            } else {
                ProgressView(connection.statusMessage)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .overlay(alignment: .top) {
            if connection.fallbackReason == nil, let failure = receiver.failureMessage {
                notice(failure)
            }
        }
        .onAppear { connection.start() }
        .onDisappear { connection.stop() }
    }

    private func notice(_ message: String) -> some View {
        Text(message)
            .font(.footnote)
            .padding(8)
            .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))
            .padding(.top, 8)
    }
}
