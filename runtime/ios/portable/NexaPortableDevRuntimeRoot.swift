import SwiftUI

/// Opt-in development root for hosts that link NexaRuntimeFFI and ship the
/// portable renderer. Existing generated DevRuntime roots remain Dev IR based.
@MainActor
struct NexaPortableDevRuntimeRoot: View {
    @State private var connection: NexaPortableDevConnection

    init(
        serverURL: String,
        sessionToken: String,
        protocolVersion: Int,
        devIRFormatVersion: Int
    ) {
        _connection = State(initialValue: NexaPortableDevConnection(
            serverURL: serverURL,
            sessionToken: sessionToken,
            protocolVersion: protocolVersion,
            devIRFormatVersion: devIRFormatVersion
        ))
    }

    var body: some View {
        let receiver = connection.receiver
        Group {
            if let session = receiver.presentedSession,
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
            if let failure = receiver.failureMessage {
                Text(failure)
                    .font(.footnote)
                    .padding(8)
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))
                    .padding(.top, 8)
            }
        }
        .onAppear { connection.start() }
        .onDisappear { connection.stop() }
    }
}
