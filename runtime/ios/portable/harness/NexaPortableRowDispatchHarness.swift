import Foundation
import NexaRuntimeFFI

/// macOS-host harness for ABI 9 row-action dispatch + dynamic colors
/// (Sub-Track 1A), mirroring the Abi56 fixture harness build shape:
///
/// `.nx` (`NexaPortableRowDispatchFixture.nx`) -> Rust
/// `compile_portable` -> `.nxb` -> real Rust FFI load
/// (`NexaPortableRuntimeBootstrap.open`) -> native decode/mount ->
/// row-argument supply (`nexaPortableRowActionArguments`) ->
/// live reorder -> async row dispatch through the session ->
/// dynamic-color evaluation (`resolvedStyle`).
///
/// Proofs:
/// 1. Tap-time supply: row context 1 yields `[utf8 "grace", i32 1]`;
///    after the Rotate button reorders the live collection, the
///    same context yields the row's new item (`"linus"`).
/// 2. End-to-end: dispatching the async row action with row-0
///    arguments after rotation sets `picked == "grace"` /
///    `pickedIndex == 0` in VM state (the handler observes the
///    exact item/index supplied for that row).
/// 3. Dynamic colors: the conditional text color resolves through
///    `resolvedStyle` to `#138FB3`, and after the Toggle button
///    flips the condition it resolves to `#9660DA`; the
///    state-bound column background stays a dynamic field.
@MainActor
enum NexaPortableRowDispatchHarness {
    private enum Failure: Error, CustomStringConvertible {
        case message(String)
        var description: String {
            switch self {
            case let .message(message): message
            }
        }
    }

    private static func allNodes(_ node: NexaPortableNode) -> [NexaPortableNode] {
        var result = [node]
        switch node {
        case let .column(_, _, children), let .row(_, _, children), let .stack(_, children):
            for child in children { result += allNodes(child) }
        case let .styled(_, _, child), let .branch(_, _, child), let .componentRef(_, _, child):
            result += allNodes(child)
        case let .virtualizedCount(_, _, rowTemplate, _):
            result += allNodes(rowTemplate)
        case let .virtualizedSections(_, _, _, headers, rowTemplate):
            for header in headers { result += allNodes(header) }
            result += allNodes(rowTemplate)
        case let .image(_, _, _, _, _, _, _, placeholder):
            if let placeholder { result += allNodes(placeholder) }
        case let .navigateLabel(_, label, _):
            result += allNodes(label)
        case .text, .button, .navigate:
            break
        }
        return result
    }

    private static func buttonID(in node: NexaPortableNode, title: String) -> UInt32? {
        for candidate in allNodes(node) {
            if case let .button(_, .constant(label), functionID) = candidate, label == title {
                return functionID
            }
        }
        return nil
    }

    static func returns(_ file: String) async throws {
        let fields: [NexaPortableStyleFieldValue] = [
            .init(field: 200, source: .constant(.utf8("plugin.test"))),
            .init(field: 201, source: .constant(.i64(101))),
            .init(field: 210, source: .constant(.utf8("clip"))),
            .init(field: 211, source: .constant(.i64(-45)))
        ]
        var invoked: UInt32?
        func resolve() -> NexaPortableAdapters.Input? {
            NexaPortableAdapters.resolve(fields, value: { source in
                if case .constant(let value) = source { return value }
                return nil
            }, dispatch: { invoked = $0 })?.2
        }
        precondition(resolve() == nil)
        NexaPortableAdapters.register("plugin.test", factory: .init(argumentCount: 1,
            make: { _ in NexaAdapterView() }, update: { _, _ in }))
        guard let input = resolve(), input.componentRef == -45, input.arguments == [.utf8("clip")] else {
            throw Failure.message("adapter input")
        }
        input.invoke(0)
        precondition(invoked == 101)
        NexaPortableAdapters.register("plugin.test", factory: nil)
        precondition(resolve() == nil)
        var types: [UInt8] = []
        NexaRegisterType.optional(.list(.value(42))).encode(to: &types)
        precondition(types == [10, 8, 9, 42, 0, 0, 0])
        precondition(NexaGenericCompletion.typedFailure(.init(tag: 2, bytes: [1, 0, 0, 0])).wire.0 == 3)
        precondition(NexaGenericCompletion.failure("bad").wire.1.bytes == Array("bad".utf8))
        precondition(NexaGenericCompletion.void.wire.0 == 1)
        precondition(NexaNavigationEvent.decode([0]) == nil)
        let objects = NexaSnapshotObjects()
        func decode(_ bytes: [UInt8]) -> NexaPortableBindingValue? {
            decodeStateValue(tag: 8, payload: bytes, allowComposite: true, objects: objects)
        }
        let obj: [UInt8] = [12, 3, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 1]
        precondition(decode(obj) == .composite(.object(typeID: 3, id: 1, fields: [.bool(true)])))
        precondition(decode(Array(obj.dropLast()) + [0]) == decode(obj))
        precondition(decode([11, 2]) == nil && decode([12] + Array(repeating: 0, count: 16)) == nil)
        precondition(decode([13, 1, 0, 0, 0, 1, 1, 0, 0]) == nil)
        precondition(decode([13, 1, 0, 0, 0, 1, 0, 0, 0, 11, 0]) ==
            .composite(.closure(function: 1, captures: [.optional(nil)])))
        let data = try Data(contentsOf: URL(fileURLWithPath: file))
        for (button, expected) in [("Pick", "Alice"), ("Cancel", "cancelled")] {
            guard case .ready(let session) = NexaPortableRuntimeBootstrap.open(program: data),
                  let mount = session.state.mountedProgram,
                  let start = mount.app.screens.compactMap(\.onAppear).first,
                  let picker = mount.app.screens.first(where: { buttonID(in: $0.content, title: button) != nil }),
                  let back = buttonID(in: picker.content, title: button) else { throw Failure.message("missing return fixture screens") }
            session.dispatch(functionID: start)
            for _ in 0..<100 where session.navigationPath.isEmpty { await Task.yield() }
            guard session.navigationPath == [picker.id] else { throw Failure.message("push failed: \(String(describing: session.state.failure))") }
            session.dispatch(functionID: back)
            guard session.navigationPath.isEmpty, session.state.failure == nil,
                  let entries = session.state.mountedProgram?.stateValues,
                  entries.contains(where: { $0.value == .utf8(expected) }) else {
                throw Failure.message("return failed: \(String(describing: session.state.failure))")
            }
            if button == "Pick" {
                guard entries.contains(where: {
                    if case .composite(.optional(.object(_, _, let fields))) = $0.value { return fields == [.i32(7)] }
                    return false
                }) else { throw Failure.message("missing optional object") }
            }
        }
        print("PASS · ABI 10 class, optional, push, typed return and cancellation")
    }

    static func run(programPath: String) async throws {
        let program = try Data(contentsOf: URL(fileURLWithPath: programPath))
        let session: NexaPortableRuntimeSession
        switch NexaPortableRuntimeBootstrap.open(program: program) {
        case let .ready(ready): session = ready
        case let .runtimeFailure(status):
            throw Failure.message("Rust portable runtime load failed (status \(status.rawValue))")
        case .runtimeUnavailable:
            throw Failure.message("Rust portable runtime could not be created")
        case .invalidProgram:
            // Diagnostic: distinguish FFI load rejection from native
            // decode rejection by driving the runtime directly.
            if let runtime = NexaPortableRuntime() {
                var loadStatus = NEXA_FFI_OK
                switch runtime.loadProgramWithTimeSleepCapability(program, generation: 1) {
                case let .loadResult(status): loadStatus = status
                case let .registrationFailed(status): loadStatus = status
                }
                let snapshot = runtime.decodedProgramSnapshot()
                switch snapshot {
                case .decoded:
                    throw Failure.message("fixture rejected after decode at mount (load=\(loadStatus.rawValue))")
                case let .runtimeFailure(status):
                    throw Failure.message("fixture rejected at load/snapshot (load=\(loadStatus.rawValue), snapshot=\(status.rawValue))")
                case .invalidProgram:
                    var detail = "unknown"
                    let (snapStatus, snap) = runtime.snapshot()
                    if let snap {
                        do {
                            _ = try NexaPortableProgramDecoder.decode(snap)
                            detail = "decode unexpectedly succeeded"
                        } catch let error as NexaPortableProgramDecodeError {
                            detail = "\(error)"
                        } catch {
                            detail = "\(error)"
                        }
                    } else {
                        detail = "snapshot failed \(snapStatus.rawValue)"
                    }
                    throw Failure.message("fixture rejected by native decoder (load=\(loadStatus.rawValue)): \(detail)")
                }
            }
            throw Failure.message("row-dispatch fixture program was rejected by the host")
        }
        guard let mounted = session.state.mountedProgram else {
            throw Failure.message("session did not publish a mounted program")
        }
        let screen = mounted.app.screens.first { $0.id == mounted.app.initialScreen }
        guard let screen else { throw Failure.message("initial screen is missing") }
        let nodes = allNodes(screen.content)

        // Binding keys for the picked/pickedIndex text probes.
        var pickedKey: NexaPortableBindingKey?
        var pickedIndexKey: NexaPortableBindingKey?
        for candidate in nodes {
            if case let .text(_, .binding(key, _)) = candidate {
                if pickedKey == nil { pickedKey = key } else if pickedIndexKey == nil { pickedIndexKey = key }
            }
        }
        guard let pickedKey, let pickedIndexKey else {
            throw Failure.message("picked/pickedIndex text bindings are missing")
        }

        // Collection-row recognition wrapper (decoder field 230) +
        // the row button inside its template.
        var collection: NexaPortableExtractionSource?
        for candidate in nodes {
            if case let .styled(_, style, _) = candidate,
               let entry = style.dynamicFields.first(where: { $0.field == nexaPortableRowCollectionField }),
               case let .extraction(source) = entry.source {
                collection = source
            }
        }
        guard let collection else {
            throw Failure.message("decoder did not mark the collection row wrapper")
        }
        guard let pickFunction = buttonID(in: screen.content, title: "Pick"),
              let rotateFunction = buttonID(in: screen.content, title: "Rotate"),
              let toggleFunction = buttonID(in: screen.content, title: "Toggle") else {
            throw Failure.message("fixture buttons are missing")
        }

        func rowArguments(_ row: Int) -> [NexaPortableAsyncValue] {
            nexaPortableRowActionArguments(
                bindings: mounted.bindings,
                context: NexaPortableRowContext(collection: collection, rowIndex: row, sectionIndex: nil)
            )
        }

        // 1. Tap-time supply follows the live collection.
        guard rowArguments(1) == [.utf8("grace"), .i32(1)] else {
            throw Failure.message("row 1 arguments are not [grace, 1]: \(rowArguments(1))")
        }
        session.dispatch(functionID: rotateFunction)
        guard session.state.failure == nil,
              let rotated = session.state.mountedProgram else {
            throw Failure.message("rotate dispatch failed: \(String(describing: session.state.failure))")
        }
        if rotated.bindings !== mounted.bindings {
            // Refresh publishes into the same store; fall through with
            // the mounted snapshot's store for the reads below.
        }
        let liveBindings = rotated.bindings
        func liveRowArguments(_ row: Int) -> [NexaPortableAsyncValue] {
            nexaPortableRowActionArguments(
                bindings: liveBindings,
                context: NexaPortableRowContext(collection: collection, rowIndex: row, sectionIndex: nil)
            )
        }
        guard liveRowArguments(1) == [.utf8("linus"), .i32(1)],
              liveRowArguments(0) == [.utf8("grace"), .i32(0)] else {
            throw Failure.message("post-rotate row arguments mismatch: \(liveRowArguments(0)) / \(liveRowArguments(1))")
        }

        // 2. End-to-end async row dispatch with exact arguments.
        session.dispatch(functionID: pickFunction, arguments: liveRowArguments(0))
        guard session.state.failure == nil else {
            throw Failure.message("row dispatch failed: \(String(describing: session.state.failure))")
        }
        var pickedValue: NexaPortableBindingValue?
        for _ in 0..<200 {
            if let current = session.state.mountedProgram {
                pickedValue = current.bindings.values[pickedKey]
                if pickedValue == .utf8("grace") { break }
            }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        guard pickedValue == .utf8("grace") else {
            throw Failure.message("handler did not observe grace, got \(String(describing: pickedValue))")
        }
        guard session.state.mountedProgram?.bindings.values[pickedIndexKey] == .i32(0) else {
            throw Failure.message("handler did not observe index 0")
        }

        // 3. Dynamic colors through resolvedStyle.
        guard let liveMounted = session.state.mountedProgram else {
            throw Failure.message("session lost its mounted program")
        }
        let host = NexaPortableNodeHost(
            node: screen.content,
            bindings: liveMounted.bindings,
            dispatch: { _, _, _ in }
        )
        var conditionalTextColor: NexaPortableStyleColor?
        var sawStateBoundBackground = false
        for candidate in allNodes(liveMounted.app.screens.first { $0.id == liveMounted.app.initialScreen }!.content) {
            if case let .styled(_, style, _) = candidate {
                for entry in style.dynamicFields {
                    if entry.field == 16, case .conditional = entry.source {
                        conditionalTextColor = host.resolvedStyle(style).textColor
                    }
                    if entry.field == 7 {
                        sawStateBoundBackground = true
                    }
                }
            }
        }
        guard conditionalTextColor == .rgba(0x13, 0x8f, 0xb3, 0xff) else {
            throw Failure.message("conditional color did not resolve to #138FB3: \(String(describing: conditionalTextColor))")
        }
        guard sawStateBoundBackground else {
            throw Failure.message("state-bound background dynamic field is missing")
        }
        session.dispatch(functionID: toggleFunction)
        guard session.state.failure == nil,
              let toggled = session.state.mountedProgram else {
            throw Failure.message("toggle dispatch failed")
        }
        let toggledHost = NexaPortableNodeHost(
            node: screen.content,
            bindings: toggled.bindings,
            dispatch: { _, _, _ in }
        )
        var flippedColor: NexaPortableStyleColor?
        for candidate in allNodes(toggled.app.screens.first { $0.id == toggled.app.initialScreen }!.content) {
            if case let .styled(_, style, _) = candidate {
                for entry in style.dynamicFields where entry.field == 16 {
                    flippedColor = toggledHost.resolvedStyle(style).textColor
                }
            }
        }
        guard flippedColor == .rgba(0x96, 0x60, 0xda, 0xff) else {
            throw Failure.message("conditional color did not flip to #9660DA: \(String(describing: flippedColor))")
        }
        print("NexaPortableRowDispatchHarness: PASS · row args [item,index] follow live reorder, async handler observes exact item, conditional+state-bound colors evaluate per render")
    }
}

@main
struct NexaPortableRowDispatchMain {
    @MainActor
    static func main() async {
        guard CommandLine.arguments.count == 3 else {
            fputs("usage: NexaPortableRowDispatchHarness <program.nxb>\n", stderr)
            exit(EXIT_FAILURE)
        }
        let row = NexaPortableSectionRowID(section: 1, row: 23)
        precondition(row == NexaPortableSectionRowID(section: 1, row: 23))
        precondition(Set([row, NexaPortableSectionRowID(section: 12, row: 3)]).count == 2)
        do {
            try await NexaPortableRowDispatchHarness.run(programPath: CommandLine.arguments[1])
            try await NexaPortableRowDispatchHarness.returns(CommandLine.arguments[2])
        } catch {
            fputs("NexaPortableRowDispatchHarness: FAIL · \(error)\n", stderr)
            exit(EXIT_FAILURE)
        }
    }
}
