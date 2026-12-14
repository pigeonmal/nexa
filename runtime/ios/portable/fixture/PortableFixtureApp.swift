import Foundation
import SwiftUI

@main
struct NexaPortableFixtureApp: App {
    var body: some Scene {
        WindowGroup {
            NexaPortableFixtureRoot()
        }
    }
}

@MainActor
private struct NexaPortableFixtureRoot: View {
    @State private var session: NexaPortableRuntimeSession?
    @State private var loadError: String?
    @State private var transportStatus = "Transport fixture not run"
    @State private var isRunningTransportFixture = false

    var body: some View {
        Group {
            if let session, let mounted = session.state.mountedProgram {
                ZStack(alignment: .bottomTrailing) {
                    NexaPortableRuntimeHost(session: session)
                    VStack(alignment: .trailing, spacing: 6) {
                        Text("VM revision \(mounted.stateRevision)")
                            .font(.caption2)
                            .accessibilityIdentifier("portable-fixture-vm-revision")
                        Text(transportStatus)
                            .font(.caption2)
                            .accessibilityIdentifier("portable-fixture-transport-status")
                        Button(isRunningTransportFixture ? "Checking transport…" : "Run transport check") {
                            runTransportFixture()
                        }
                        .disabled(isRunningTransportFixture)
                        .accessibilityIdentifier("portable-fixture-transport-run")
                    }
                    .padding(8)
                    .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 8))
                    .padding(8)
                }
            } else if let loadError {
                Text(loadError)
                    .accessibilityIdentifier("portable-fixture-error")
            } else {
                ProgressView("Loading portable program…")
            }
        }
        .task {
            guard session == nil, loadError == nil else { return }
            loadPortableProgram()
        }
    }

    private func loadPortableProgram() {
        guard let url = Bundle.main.url(forResource: "portable-counter", withExtension: "nxb"),
              let program = try? Data(contentsOf: url) else {
            loadError = "The checked portable-counter.nxb fixture is missing."
            return
        }
        switch NexaPortableRuntimeBootstrap.open(program: program) {
        case let .ready(session):
            self.session = session
        case let .runtimeFailure(status):
            loadError = "Rust portable runtime load failed (status \(status.rawValue))."
        case .runtimeUnavailable:
            loadError = "The Rust portable runtime could not be created."
        case .invalidProgram:
            loadError = "The checked portable program was rejected by the host."
        }
    }

    private func runTransportFixture() {
        guard !isRunningTransportFixture else { return }
        guard let baselineURL = Bundle.main.url(forResource: "portable-counter", withExtension: "nxb"),
              let baseline = try? Data(contentsOf: baselineURL),
              let confirmedURL = Bundle.main.url(forResource: "portable-counter-confirm", withExtension: "nxpd"),
              let confirmedDelta = try? Data(contentsOf: confirmedURL),
              let rollbackURL = Bundle.main.url(forResource: "portable-counter-rollback", withExtension: "nxpd"),
              let rollbackDelta = try? Data(contentsOf: rollbackURL) else {
            transportStatus = "FAIL · transport fixture assets are missing"
            return
        }
        isRunningTransportFixture = true
        Task { @MainActor in
            transportStatus = await NexaPortableDevConnectionFixture.run(
                baselineProgram: baseline,
                confirmedDelta: confirmedDelta,
                rollbackDelta: rollbackDelta
            )
            isRunningTransportFixture = false
        }
    }
}
