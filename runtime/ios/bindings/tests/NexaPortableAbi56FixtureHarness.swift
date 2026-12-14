import Foundation

/// End-to-end ABI 6 fixture harness (macOS host):
/// `.nx` (`portable-abi56-records.nx`) -> Rust `compile_portable` -> `.nxb`
/// -> real Rust FFI load (`NexaPortableRuntimeBootstrap.open`) -> native
/// decode/mount -> rendered binding assertions -> button dispatch through
/// the VM -> refreshed binding assertion.
///
/// Aggregate record/enum/list state is asserted in the decoded snapshot's
/// composite state values; the for-loop action counts it into scalar
/// `total` (3 + 4 + 1 + 2 + 3 + 100 = 113).
@MainActor
enum NexaPortableAbi56FixtureHarness {
    private enum Failure: Error, CustomStringConvertible {
        case message(String)
        var description: String {
            switch self {
            case let .message(message): message
            }
        }
    }

    static func run(programPath: String) throws {
        let program = try Data(contentsOf: URL(fileURLWithPath: programPath))
        let session: NexaPortableRuntimeSession
        switch NexaPortableRuntimeBootstrap.open(program: program) {
        case let .ready(ready): session = ready
        case let .runtimeFailure(status):
            throw Failure.message("Rust portable runtime load failed (status \(status.rawValue))")
        case .runtimeUnavailable:
            throw Failure.message("Rust portable runtime could not be created")
        case .invalidProgram:
            throw Failure.message("ABI 6 fixture program was rejected by the host")
        }
        guard let mounted = session.state.mountedProgram else {
            throw Failure.message("session did not publish a mounted program")
        }

        let screen = mounted.app.screens.first { $0.id == mounted.app.initialScreen }
        guard let screen else { throw Failure.message("initial screen is missing") }
        guard case let .column(_, _, children) = screen.content, children.count == 2 else {
            throw Failure.message("initial screen content is not the expected two-child column")
        }
        guard case let .text(_, .binding(textKey, fallback)) = children[0], fallback == "0" else {
            throw Failure.message("total text is not bound with fallback 0")
        }
        guard case let .button(_, .constant(buttonTitle), functionID) = children[1],
              buttonTitle == "Sum points" else {
            throw Failure.message("sum button is missing or mislabeled")
        }
        guard mounted.bindings.values[textKey] == .i32(0) else {
            throw Failure.message("initial total binding is not i32(0)")
        }

        let composites = mounted.stateValues.map(\.value)
        guard composites.contains(where: { entry in
            if case let .composite(.record(_, fields)) = entry {
                return fields == [.i32(3), .i32(4)]
            }
            return false
        }) else { throw Failure.message("aggregate Point record state is missing from the snapshot") }
        guard composites.contains(where: { entry in
            if case let .composite(.enumValue(_, variant, payload)) = entry {
                return variant == 1 && payload == nil
            }
            return false
        }) else { throw Failure.message("aggregate Color.green enum state is missing from the snapshot") }
        guard composites.contains(where: { entry in
            if case let .composite(.list(items)) = entry {
                return items == [.i32(1), .i32(2), .i32(3)]
            }
            return false
        }) else { throw Failure.message("aggregate values list state is missing from the snapshot") }

        session.dispatch(functionID: functionID)
        guard session.state.failure == nil else {
            throw Failure.message("button dispatch failed: \(String(describing: session.state.failure))")
        }
        guard let refreshed = session.state.mountedProgram else {
            throw Failure.message("session lost its mounted program after dispatch")
        }
        guard refreshed.bindings.values[textKey] == .i32(113) else {
            throw Failure.message("total after dispatch is not i32(113): \(String(describing: refreshed.bindings.values[textKey]))")
        }
        print("NexaPortableAbi56FixtureHarness: PASS · FFI load, native decode, aggregate state, dispatch total=113")
    }
}

@main
struct NexaPortableAbi56FixtureMain {
    @MainActor
    static func main() async {
        guard CommandLine.arguments.count == 2 else {
            fputs("usage: NexaPortableAbi56FixtureHarness <program.nxb>\n", stderr)
            exit(EXIT_FAILURE)
        }
        do {
            try NexaPortableAbi56FixtureHarness.run(programPath: CommandLine.arguments[1])
        } catch {
            fputs("NexaPortableAbi56FixtureHarness: FAIL · \(error)\n", stderr)
            exit(EXIT_FAILURE)
        }
    }
}
