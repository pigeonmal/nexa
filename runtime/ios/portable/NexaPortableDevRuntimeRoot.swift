import SwiftUI

/// Development root for hosts that link NexaRuntimeFFI and ship the portable
/// renderer. Portable selection is the default: the connection negotiates
/// `program_delta_v1` (NXPF baseline + NXPD deltas) and mounts the typed
/// session. When the server does not negotiate it, or the program is outside
/// the portable subset, this root renders the Dev IR runtime and keeps an
/// overlay diagnostic stating why the fallback happened. The fallback is
/// explicit, never silent.
@MainActor
struct NexaPortableDevRuntimeRoot: View {
    @StateObject private var connection: NexaPortableDevConnection
    private let serverURL: String
    private let sessionToken: String

    init(
        serverURL: String,
        sessionToken: String,
        protocolVersion: Int,
        devIRFormatVersion: Int
    ) {
        self.serverURL = serverURL
        self.sessionToken = sessionToken
        _connection = StateObject(wrappedValue: NexaPortableDevConnection(
            serverURL: serverURL,
            sessionToken: sessionToken,
            protocolVersion: protocolVersion,
            devIRFormatVersion: devIRFormatVersion
        ))
    }

    var body: some View {
        NexaPortableDevRuntimeRootContent(
            connection: connection,
            receiver: connection.receiver,
            serverURL: serverURL,
            sessionToken: sessionToken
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
    let serverURL: String
    let sessionToken: String

    var body: some View {
        Group {
            if let fallback = connection.fallbackReason {
                NexaDevRuntimeRoot(serverURL: serverURL, sessionToken: sessionToken)
                    .overlay(alignment: .top) {
                        notice(fallback.message)
                    }
            } else if let session = receiver.presentedSession,
               let generation = session.state.mountedProgram?.generation {
                NexaPortableRuntimeHost(session: session)
                    .task(id: generation) {
                        guard receiver.hasPendingLiveActivation else { return }
                        await Task.yield()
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
