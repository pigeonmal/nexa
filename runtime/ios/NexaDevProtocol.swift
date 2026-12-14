import Combine
import CoreText
import Foundation
import QuartzCore
import SwiftUI

/// Test-only render fence.
///
/// An acknowledgement proves that Dev IR was committed, not that SwiftUI has
/// presented a frame that reads it. The store arms this fence with the installed
/// render generation; a probe view reports the next body evaluation at that
/// generation; the first display-link tick after that evaluation is treated as
/// the presented frame. Harnesses wait for this signal before capturing pixels.
@MainActor
final class NexaDevFrameFence {
    // Report one rendered frame for each installed revision so `nexa dev`
    // can measure commit-to-present latency without a test harness.
    private var isEnabled = true
    private var pendingRevision: String?
    private var pendingGeneration = 0
    private var lastComposedGeneration = -1
    private var frameCounter: UInt64 = 0
    private var displayLink: CADisplayLink?
    var onPresented: ((String, UInt64) -> Void)?

    func configure(enabled: Bool) {
        isEnabled = enabled
        if !enabled { reset() }
    }

    func arm(revision: String, generation: Int) {
        guard isEnabled else { return }
        pendingRevision = revision
        pendingGeneration = generation
        if lastComposedGeneration == generation {
            schedulePresentedFrameCheck()
        }
    }

    /// Called by the root view after SwiftUI evaluated `generation`.
    func noteComposed(generation: Int) {
        guard isEnabled else { return }
        lastComposedGeneration = generation
        guard pendingRevision != nil, generation == pendingGeneration else { return }
        schedulePresentedFrameCheck()
    }

    private func schedulePresentedFrameCheck() {
        guard displayLink == nil else { return }
        let link = CADisplayLink(target: self, selector: #selector(tick(_:)))
        link.add(to: .main, forMode: .common)
        displayLink = link
    }

    @objc private func tick(_ link: CADisplayLink) {
        guard isEnabled,
              let revision = pendingRevision,
              lastComposedGeneration == pendingGeneration
        else {
            stop()
            return
        }
        let frameId = frameCounter + 1
        frameCounter = frameId
        pendingRevision = nil
        stop()
        onPresented?(revision, frameId)
    }

    private func stop() {
        displayLink?.invalidate()
        displayLink = nil
    }

    func reset() {
        stop()
        pendingRevision = nil
        pendingGeneration = 0
        lastComposedGeneration = -1
    }
}

struct NexaDevDiagnostic: Identifiable, Equatable {
    let id = UUID()
    let file: String
    let line: Int
    let column: Int
    let message: String
    let stackTrace: String?

    init(file: String, line: Int, column: Int, message: String, stackTrace: String? = nil) {
        self.file = file
        self.line = line
        self.column = column
        self.message = message
        self.stackTrace = stackTrace
    }

    var sourceLocation: String { "\(file):\(line):\(column)" }
    var compactSourceLocation: String {
        "\(URL(fileURLWithPath: file).lastPathComponent):\(line):\(column)"
    }
    var isRuntimeFailure: Bool { file == "<runtime>" }
}

/// WebSocket protocol and session management for the Nexa development runtime.
@MainActor
final class NexaDevRuntime: ObservableObject {
    @Published var module: [String: Any]?
    @Published var diagnostics: [NexaDevDiagnostic] = []
    @Published var performanceOverlayEnabled = false
    let store = NexaDevStateStore()
    let frameFence = NexaDevFrameFence()

    private let serverURL: String
    private let sessionToken: String
    private var socket: URLSessionWebSocketTask?
    private var connectionTask: Task<Void, Never>?
    private var isConnecting = false
    private var currentRevision: String?
    private var typedProgram: NexaDevValue?
    /// Latest native bridge for worker-side copy-on-write delta preparation.
    /// Kept separate so function-only and screen-only edits do not publish a
    /// root module replacement and invalidate unrelated SwiftUI scopes.
    private var typedNativeModule: [String: Any]?
    private var storeSubscription: AnyCancellable?

    init(serverURL: String, sessionToken: String) {
        self.serverURL = serverURL
        self.sessionToken = sessionToken
        store.onRuntimeFailure = { [weak self] error, stackTrace in
            self?.reportRuntimeFailure(error, stackTrace: stackTrace)
        }
        frameFence.onPresented = { [weak self] revision, frameId in
            self?.sendFramePresented(revision: revision, frameId: frameId)
        }
        storeSubscription = store.objectWillChange.sink { [weak self] _ in
            self?.objectWillChange.send()
        }
    }

    func reportRuntimeFailure(_ error: Error, stackTrace: String) {
        let located = error as? NexaDevLocatedRuntimeError
        let pluginFailure = error as? NexaDevPluginFailure
        let message = located?.underlying.localizedDescription ?? String(describing: error)
        diagnostics = [NexaDevDiagnostic(
            file: located?.sourceFile ?? pluginFailure?.sourceFile ?? "<runtime>",
            line: located?.line ?? pluginFailure?.sourceLine ?? 1,
            column: located?.column ?? pluginFailure?.sourceColumn ?? 1,
            message: message,
            stackTrace: "\(message)\n\nCall stack:\n\(stackTrace)"
        )]
    }

    func startConnection() {
        guard connectionTask == nil else { return }
        connectionTask = Task { [weak self] in
            await self?.connect()
            self?.connectionTask = nil
        }
    }

    func connect() async {
        guard !isConnecting, let url = URL(string: serverURL) else { return }
        isConnecting = true
        defer {
            socket = nil
            isConnecting = false
        }

        var retryDelayNanoseconds: UInt64 = 50_000_000
        while !Task.isCancelled {
            let socket = URLSession.shared.webSocketTask(with: url)
            // Initial Dev IR for a real app can exceed URLSession's default
            // receive cap. This setting is debug transport only; AOT apps do
            // not buffer or interpret Dev IR modules.
            socket.maximumMessageSize = 32 * 1024 * 1024
            self.socket = socket
            socket.resume()
            do {
                let hello = try Self.encode([
                    NexaDevKeys.type: NexaDevKeys.msgHello,
                    NexaDevKeys.payload: [
                        NexaDevKeys.protocolVersion: NexaDevSchema.protocolVersion,
                        NexaDevKeys.devIRFormatVersion: NexaDevSchema.devIRFormatVersion,
                        NexaDevKeys.sessionToken: sessionToken,
                        NexaDevKeys.target: NexaDevSchema.targetPlatform,
                    ],
                ])
                // URLSession queues writes until the WebSocket upgrade is complete.
                try await withTaskCancellationHandler {
                    try await socket.send(.string(hello))
                } onCancel: {
                    socket.cancel(with: .goingAway, reason: nil)
                }
                retryDelayNanoseconds = 50_000_000
                while !Task.isCancelled {
                    let message = try await withTaskCancellationHandler {
                        try await socket.receive()
                    } onCancel: {
                        socket.cancel(with: .goingAway, reason: nil)
                    }
                    switch message {
                    case let .string(text):
                        receive(text)
                    case let .data(data):
                        var base: NexaDevProgramBase?
                        if let revision = currentRevision,
                           let typedProgram,
                           let nativeModule = typedNativeModule {
                            base = NexaDevProgramBase(
                                revision: revision,
                                module: typedProgram,
                                nativeModule: nativeModule
                            )
                        }
                        guard let frame = await NexaDevProgramFrame.decode(data, base: base) else {
                            requestFullModule()
                            continue
                        }
                        guard !Task.isCancelled else { return }
                        receive(frame)
                    @unknown default:
                        throw URLError(.cannotDecodeContentData)
                    }
                }
            } catch {
                print("Nexa dev connection ended: \(error); retrying")
            }
            socket.cancel(with: Task.isCancelled ? .goingAway : .normalClosure, reason: nil)
            self.socket = nil
            if !Task.isCancelled {
                try? await Task.sleep(nanoseconds: retryDelayNanoseconds)
                retryDelayNanoseconds = min(retryDelayNanoseconds * 2, 1_000_000_000)
            }
        }
    }

    private func receive(_ text: String) {
        guard let data = text.data(using: .utf8),
              let envelope = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let kind = envelope[NexaDevKeys.type] as? String,
              let payload = envelope[NexaDevKeys.payload] as? [String: Any]
        else { return }

        switch kind {
        case NexaDevKeys.msgWelcome:
            let serverProtocol = payload[NexaDevKeys.protocolVersion] as? Int
            let serverFormat = payload[NexaDevKeys.devIRFormatVersion] as? Int
            if serverProtocol != NexaDevSchema.protocolVersion || serverFormat != NexaDevSchema.devIRFormatVersion {
                let message = "Incompatible dev server (protocol v\(serverProtocol.map(String.init) ?? "?"), Dev IR v\(serverFormat.map(String.init) ?? "?"); host supports protocol v\(NexaDevSchema.protocolVersion), Dev IR v\(NexaDevSchema.devIRFormatVersion)). Rebuild the dev host."
                diagnostics = [NexaDevDiagnostic(file: "<dev-protocol>", line: 1, column: 1, message: message)]
                print(message)
                socket?.cancel(with: .policyViolation, reason: nil)
                return
            }
        case NexaDevKeys.msgRebuildRequired:
            let message = payload[NexaDevKeys.reason] as? String ?? "Dev host rebuild required."
            diagnostics = [NexaDevDiagnostic(file: "<dev-protocol>", line: 1, column: 1, message: message)]
            print(message)
        case NexaDevKeys.msgDiagnostics:
            diagnostics = (payload[NexaDevKeys.diagnostics] as? [[String: Any]] ?? []).map { diagnostic in
                let file = diagnostic[NexaDevKeys.file] as? String ?? "<unknown>"
                let line = max(diagnostic[NexaDevKeys.line] as? Int ?? 1, 1)
                let column = max(diagnostic[NexaDevKeys.column] as? Int ?? 1, 1)
                let message = diagnostic[NexaDevKeys.message] as? String ?? "compile error"
                let value = NexaDevDiagnostic(file: file, line: line, column: column, message: message)
                print("\(value.sourceLocation): \(message)")
                return value
            }
        case NexaDevKeys.msgRestart:
            if let module { store.hotRestart(module: module) }
            print("Nexa dev hot restart: \(payload[NexaDevKeys.reason] ?? "requested")")
        case NexaDevKeys.msgPerformanceOverlay:
            performanceOverlayEnabled = payload[NexaDevKeys.enabled] as? Bool ?? false
        case NexaDevKeys.msgRuntimeTrace:
            store.runtimeTraceEnabled = payload[NexaDevKeys.enabled] as? Bool ?? false
        case NexaDevKeys.msgFrameFence:
            frameFence.configure(enabled: payload[NexaDevKeys.enabled] as? Bool ?? false)
        default:
            break
        }
    }

    private func receive(_ frame: NexaDevProgramFrame) {
        switch frame {
        case let .snapshot(snapshot):
            let nextModule = snapshot.nativeModule
            store.install(
                module: nextModule,
                identities: snapshot.identities,
                expressionPrograms: snapshot.expressionPrograms
            )
            store.installTranslations(snapshot.translations)
            installDevFontAssets(snapshot.fontAssets)
            currentRevision = snapshot.revision
            typedProgram = snapshot.module
            typedNativeModule = nextModule
            diagnostics = []
            module = nextModule
            frameFence.arm(revision: snapshot.revision, generation: store.renderGeneration)
            acknowledge(snapshot.revision)
            print("Nexa iOS DevRuntime applied module \(snapshot.revision)")
        case .snapshotRequired:
            requestFullModule()
        case let .incompatibleFormat(format):
            let message = "Incompatible Dev IR v\(format.map(String.init) ?? "?"); host supports v\(NexaDevSchema.devIRFormatVersion). Rebuild the dev host."
            diagnostics = [NexaDevDiagnostic(file: "<dev-ir>", line: 1, column: 1, message: message)]
            print(message)
        case let .delta(update):
            guard currentRevision == update.baseRevision else {
                requestFullModule()
                return
            }
            let nextModule = update.nativeModule
            let identities = update.identities
            let installResult = store.installPatchedModule(
                nextModule,
                replacements: update.replacements,
                removals: update.removals,
                orderings: update.orderings,
                moduleUpdates: update.moduleUpdates,
                screenDeclarations: update.screenDeclarations,
                preparedExpressionPrograms: update.expressionPrograms,
                functionDeclarations: update.functionDeclarations,
                functionPrograms: update.functionPrograms,
                functionNames: Set(update.functionBodies.keys),
                functionBodies: update.functionBodies,
                identities: identities
            )
            if installResult == .fullInstallRequired {
                store.install(
                    module: nextModule,
                    identities: identities,
                    expressionPrograms: update.expressionPrograms
                )
            }
            // Publish resources only after the candidate program has committed.
            // A rejected delta must leave the visible, last-known-good runtime
            // unchanged while the host requests a fresh snapshot.
            store.applyResourceDelta(
                replacements: update.resourceReplacements,
                removals: update.resourceRemovals
            )
            NexaDevFontRegistry.applyDelta(
                replacements: update.resourceReplacements,
                removals: update.resourceRemovals
            )
            let revision = update.revision
            currentRevision = revision
            typedProgram = update.module
            typedNativeModule = nextModule
            diagnostics = []
            if installResult != .functionsOnly && installResult != .screenOnly {
                module = nextModule
            }
            let patchNanos = DispatchTime.now().uptimeNanoseconds - update.startedAt
            let patchWorkMs = Double(patchNanos) / 1_000_000.0
            frameFence.arm(revision: revision, generation: store.renderGeneration)
            acknowledge(revision)
            NSLog("Nexa iOS DevRuntime applied patch %@ (patch work %.2fms / %lluµs)", revision, patchWorkMs, patchNanos / 1000)
            print("Nexa iOS DevRuntime applied patch \(revision) (patch work \(String(format: "%.2f", patchWorkMs))ms / \(patchNanos / 1000)µs)")
        }
    }

    private func requestFullModule() {
        guard let socket else { return }
        let payload = "{\"\(NexaDevKeys.type)\":\"\(NexaDevKeys.msgRequestFullModule)\"}"
        socket.send(.string(payload)) { _ in }
    }

    private func acknowledge(_ revision: String) {
        guard let socket else { return }
        let payload = "{\"\(NexaDevKeys.type)\":\"\(NexaDevKeys.msgAcknowledge)\",\"\(NexaDevKeys.payload)\":{\"\(NexaDevKeys.revision)\":\"\(revision)\"}}"
        socket.send(.string(payload)) { _ in }
    }

    private func sendFramePresented(revision: String, frameId: UInt64) {
        guard let socket,
              let encoded = try? Self.encode([
                  NexaDevKeys.type: NexaDevKeys.msgFramePresented,
                  NexaDevKeys.payload: [
                      NexaDevKeys.revision: revision,
                      NexaDevKeys.frameId: frameId,
                  ],
              ])
        else { return }
        socket.send(.string(encoded)) { _ in }
    }

    func openInEditor(_ diagnostic: NexaDevDiagnostic) {
        guard let socket else { return }
        Task<Void, Never> {
            guard let encoded = try? Self.encode([
                NexaDevKeys.type: NexaDevKeys.msgOpenInEditor,
                NexaDevKeys.payload: [
                    NexaDevKeys.file: diagnostic.file,
                    NexaDevKeys.line: diagnostic.line,
                    NexaDevKeys.column: diagnostic.column,
                ],
            ]) else { return }
            try? await socket.send(.string(encoded))
        }
    }

    private static func encode(_ object: [String: Any]) throws -> String {
        let data = try JSONSerialization.data(withJSONObject: object)
        guard let value = String(data: data, encoding: .utf8) else {
            throw NSError(domain: "NexaDevRuntime", code: 1)
        }
        return value
    }
}

@MainActor
private enum NexaDevFontRegistry {
    private static var installed: [String: (url: URL, data: Data)] = [:]

    static func applyDelta(
        replacements: [NexaDevResourceReplacement],
        removals: [NexaDevResourceID]
    ) {
        guard replacements.contains(where: { $0.id.kind == .fontAsset })
                || removals.contains(where: { $0.kind == .fontAsset }) else {
            return
        }
        var assets = installed.mapValues { Array($0.data) }
        for id in removals where id.kind == .fontAsset {
            assets.removeValue(forKey: id.name)
        }
        for replacement in replacements {
            guard replacement.id.kind == .fontAsset,
                  case let .fontAsset(bytes) = replacement.value
            else { continue }
            assets[replacement.id.name] = bytes
        }
        install(assets)
    }

    static func install(_ encodedAssets: [String: [UInt8]]) {
        let assets = encodedAssets.reduce(into: [String: Data]()) { result, entry in
            let (family, values) = entry
            guard !values.isEmpty,
                  family.unicodeScalars.allSatisfy({ scalar in
                      scalar.isASCII && (CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "_-")).contains(scalar))
                  })
            else {
                return
            }
            result[family] = Data(values)
        }

        let staleFamilies = installed.compactMap { family, previous in
            assets[family] == previous.data ? nil : family
        }
        for family in staleFamilies {
            guard let previous = installed.removeValue(forKey: family) else { continue }
            _ = CTFontManagerUnregisterFontsForURL(previous.url as CFURL, .process, nil)
            try? FileManager.default.removeItem(at: previous.url)
        }
        guard !assets.isEmpty else { return }

        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent("NexaDevFonts", isDirectory: true)
        do {
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            for (family, data) in assets where installed[family] == nil {
                let fontURL = directory.appendingPathComponent("\(family).ttf")
                try data.write(to: fontURL, options: .atomic)
                let registered = CTFontManagerRegisterFontsForURL(fontURL as CFURL, .process, nil)
                if !registered {
                    NSLog("Nexa DevRuntime could not register custom icon font %@", family)
                }
                installed[family] = (fontURL, data)
            }
        } catch {
            NSLog("Nexa DevRuntime could not install custom icon fonts: %@", String(describing: error))
        }
    }
}

@MainActor
private func installDevFontAssets(_ assets: [String: [UInt8]]) {
    NexaDevFontRegistry.install(assets)
}
