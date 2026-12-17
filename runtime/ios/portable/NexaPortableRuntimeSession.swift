import Combine
import SwiftUI
import NexaRuntimeFFI
#if canImport(UIKit)
import UIKit
#endif

private let nexaPortableMaximumDeltaBytes = 32 * 1024 * 1024

enum NexaPortableSessionFailure {
    case runtime(NexaFfiStatus)
    case invalidProgram
    case nativePreparationFailed
    case noPendingLiveActivation
}

/// Structural problems found while preparing a decoded candidate tree.
enum NexaPortableMountError: Error {
    case invalidProgram
}

struct NexaPortableMountedProgram {
    let app: NexaPortableAppProgram
    let generation: UInt64
    let stateRevision: UInt64
    let bindings: NexaPortableBindingStore
    let stateBindings: [UInt32: [NexaPortableBindingKey]]
    /// Full five-level identities observing each canonical entry.
    let stateIdentityBindings: [NexaPortableStateIdentity: [NexaPortableBindingKey]]
    /// Complete decoded state (per-instance/composite included) captured when
    /// this projection was prepared. Live values are observed per identity
    /// through `bindings`; this array is the consistent snapshot record.
    let stateValues: [NexaPortableStateValue]
    /// Section-7 descriptors of this mount, keyed `resource-<id>`.
    var resourceDescriptors: [String: NexaPortableResourceDescriptor] = [:]
}

struct NexaPortableRuntimeSessionState {
    let mountedProgram: NexaPortableMountedProgram?
    let failure: NexaPortableSessionFailure?
}

private struct NexaPortablePendingLiveActivation {
    let lastKnownGoodRuntime: NexaPortableRuntime
    let lastKnownGoodState: NexaPortableRuntimeSessionState
}

enum NexaPortableAsyncDispatchResult {
    case empty
    case resumed(taskCompleted: Bool)
    case cancelled
    case failed(NexaFfiStatus)
}

/// Connects a verified Rust runtime snapshot to the typed native renderer.
/// Runtime calls and observable publication stay on MainActor, so a rendered
/// tree and its binding projection are committed in one session-state update.
@MainActor
final class NexaPortableRuntimeSession: ObservableObject {
    private var runtime: NexaPortableRuntime
    private var activeBindings: NexaPortableBindingStore?
    private var pendingLiveActivation: NexaPortablePendingLiveActivation?
    private var asyncTasks: Set<NexaPortableAsyncTaskToken> = []
    private var hostSleepTasks: [NexaPortableAsyncTaskToken: Task<Void, Error>] = [:]
    private var asyncEffectPump: Task<Void, Never>?
    @Published private(set) var state: NexaPortableRuntimeSessionState

    /// Minimal host-tracked Live-deferral signals. The portable renderer
    /// has no text-input node or focus tracking today, so generated hosts
    /// report first-responder state through `setTextInputFocused` and
    /// bracket non-interruptible flows with the critical-flow counter.
    /// Consumed (under `NEXA_ENABLE_OTA_STORE`) by `liveDeferralSignals`.
    private var textInputFocused = false
    private var criticalFlowDepth = 0
    private var secureStorage: [String: String] = [:]
    private let sandboxRootURL: URL = {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        return base.appendingPathComponent("NexaPortableSandbox", isDirectory: true)
    }()
    var customAsyncEffectHandler: (@Sendable (NexaPortableAsyncEffect) async -> NexaGenericCompletion?)?
    var coreEventObserver: ((NexaNavigationEvent) -> Void)?

    func setTextInputFocused(_ focused: Bool) {
        textInputFocused = focused
    }

    func beginCriticalFlow() {
        criticalFlowDepth += 1
    }

    func endCriticalFlow() {
        criticalFlowDepth = max(0, criticalFlowDepth - 1)
    }

    #if NEXA_ENABLE_OTA_STORE
    /// Signals this session can observe itself: a pending live activation
    /// is a native transition in progress, and suspended VM async tasks
    /// are non-interruptible work. Structural incompatibilities are
    /// supplied by the caller of `liveDeferReason(...)`.
    var liveDeferralSignals: NexaLiveDeferralSignals {
        NexaLiveDeferralSignals(
            nativeTransitionInProgress: pendingLiveActivation != nil,
            criticalFlowDepth: criticalFlowDepth,
            textInputFocused: textInputFocused,
            asyncWorkInFlight: !asyncTasks.isEmpty
        )
    }

    func liveDeferReason(
        navigationIncompatible: Bool = false,
        stateSchemaIncompatible: Bool = false,
        persistentMigrationNotRollbackSafe: Bool = false
    ) -> NexaLiveDeferReason {
        var signals = liveDeferralSignals
        signals.navigationIncompatible = navigationIncompatible
        signals.stateSchemaIncompatible = stateSchemaIncompatible
        signals.persistentMigrationNotRollbackSafe = persistentMigrationNotRollbackSafe
        return NexaLiveDeferralArbitration.reason(for: signals)
    }
    #endif

    /// Test/host hook run after a candidate has been fully decoded and its
    /// native projection built, immediately before the atomic swap. A throw
    /// exercises the explicit rollback path: the candidate is discarded and
    /// the active runtime, mounted tree, and state remain untouched.
    /// Production hosts leave this nil.
    var mountPreparation: ((NexaPortableMountedProgram) throws -> Void)?

    /// String/theme catalogs parsed for exactly this session's selected
    /// artifact by the OTA startup transaction (off-main at install/startup).
    /// Set before the host mount callback; a rejected candidate's session is
    /// discarded with its resolver, so candidate catalogs never render
    /// through the last-known-good/baseline session. `nil` renders compiled
    /// constants unchanged.
    var contentCatalogResolver: NexaPortableContentCatalogResolver?

    /// Screen template ids pushed onto the root screen after a Live
    /// handoff, mapped from the NXAH navigation path against the
    /// candidate program (see `NexaLiveNavigationMapping`). Empty for
    /// baseline/NextLaunch sessions (root only). Set by the Live bootstrap
    /// before the session is handed to the host mount callback, so the
    /// first render already carries the restored stack.
    var initialNavigationPath: [UInt64] = [] { didSet { navigationPath = initialNavigationPath } }
    @Published private(set) var navigationPath: [UInt64] = []
    private struct AwaitingScreen {
        let token: NexaPortableAsyncEffectToken
        let returnID: UInt32
        let depth: Int
        let parameters: ArraySlice<NexaPortableAsyncValue>
    }
    private var awaitingScreens: [AwaitingScreen] = []
    var currentScreenParameters: ArraySlice<NexaPortableAsyncValue> {
        guard let top = awaitingScreens.last, top.depth == navigationPath.count else { return [] }
        return top.parameters
    }

    func replaceNavigationPath(_ path: [UInt64]) {
        navigationPath = path
        guard let last = awaitingScreens.last, last.depth > path.count else { return }
        while let top = awaitingScreens.last, top.depth > path.count {
            guard finishScreen(top, result: nil) else { return }
        }
        _ = refresh()
    }

    private func finishScreen(_ top: AwaitingScreen, result: NexaPortableTLV?) -> Bool {
        let (status, done) = runtime.resumeGeneric(top.token, .value(.optional(result)))
        guard status == NEXA_FFI_OK else { publishFailure(.runtime(status)); return false }
        awaitingScreens.removeLast()
        if done { asyncTasks.remove(taskToken(for: top.token)) }
        else { startAsyncEffectPumpIfNeeded() }
        return true
    }

    private func handleCoreEvent(_ event: NexaNavigationEvent) -> Bool {
        guard event.stableID.hasPrefix("nexa.core.") else { return false }
        coreEventObserver?(event)
        switch event.stableID {
        case "nexa.core.keyboard.dismiss":
            #if canImport(UIKit)
            UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil)
            #endif
        case "nexa.core.haptics.selection":
            #if canImport(UIKit)
            UISelectionFeedbackGenerator().selectionChanged()
            #endif
        case "nexa.core.haptics.impact":
            #if canImport(UIKit)
            UIImpactFeedbackGenerator(style: .medium).impactOccurred()
            #endif
        case "nexa.core.haptics.notification":
            #if canImport(UIKit)
            UINotificationFeedbackGenerator().notificationOccurred(.success)
            #endif
        case "nexa.core.clipboard.set-text":
            #if canImport(UIKit)
            if let result = event.result,
               case let .utf8(text) = decodeStateValue(tag: result.tag, payload: result.bytes, allowComposite: false) {
                UIPasteboard.general.string = text
            }
            #endif
        default:
            break
        }
        return true
    }

    private func drainNavigation() -> Bool {
        while true {
            let (status, event) = runtime.pollNavigation()
            if status == NEXA_FFI_QUEUE_EMPTY { return true }
            guard let event else { publishFailure(.runtime(status)); return false }
            if NexaPortableFastListScrollRegistry.shared.dispatch(event: event) {
                continue
            }
            if handleCoreEvent(event) {
                continue
            }
            if let top = awaitingScreens.last, top.depth == navigationPath.count {
                guard event.result == nil || event.returnID == top.returnID else {
                    publishFailure(.runtime(NEXA_FFI_INVALID_TOKEN))
                    return false
                }
                guard finishScreen(top, result: event.result) else { return false }
            }
            if !navigationPath.isEmpty { navigationPath.removeLast() }
        }
    }

    var hasPendingLiveActivation: Bool { pendingLiveActivation != nil }

    init(runtime: NexaPortableRuntime) {
        self.runtime = runtime
        pendingLiveActivation = nil
        state = NexaPortableRuntimeSessionState(mountedProgram: nil, failure: nil)
        try? FileManager.default.createDirectory(at: sandboxRootURL, withIntermediateDirectories: true)
        runtime.setSandboxRoot(sandboxRootURL.path)
        syncHostEnvMetrics()
        refresh()
    }

    func syncHostEnvMetrics() {
        #if canImport(UIKit)
        let bounds = UIScreen.main.bounds
        let traits = UIScreen.main.traitCollection
        let insets = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows)
            .first(where: \.isKeyWindow)?.safeAreaInsets ?? UIEdgeInsets(top: 59, left: 0, bottom: 34, right: 0)
        runtime.setEnvMetrics(
            screenWidth: Double(bounds.width),
            screenHeight: Double(bounds.height),
            isDarkMode: traits.userInterfaceStyle == .dark,
            canGoBack: !navigationPath.isEmpty,
            insetTop: Double(insets.top),
            insetBottom: Double(insets.bottom),
            insetLeading: Double(insets.left),
            insetTrailing: Double(insets.right)
        )
        #endif
    }

    /// Runs one verified VM action and refreshes the render tree and binding
    /// values from one consistent program/state snapshot. A failed invocation
    /// or decode leaves the last successfully published tree intact.
    ///
    /// `arguments` carries the ABI 9 hidden row-action parameters
    /// (`[item, index]` / `[item, index, section]`) supplied by the
    /// node host at tap time. They forward into the async entry
    /// invocation (`nexa_runtime_start_async_v1`), the existing
    /// invoke-with-arguments FFI shape. The synchronous FFI invoke
    /// (`nexa_runtime_invoke_v1`) is zero-argument only, so a
    /// synchronous entry addressed with row arguments cannot be
    /// invoked through it and fails closed with
    /// `NEXA_FFI_INVALID_VALUE` rather than dispatching misaligned
    /// (empty) arguments into a row-action handler.
    func dispatch(
        functionID: UInt32,
        mountedInstance: UInt64 = 0,
        cancellationScope: UInt64 = 0,
        arguments: [NexaPortableAsyncValue] = []
    ) {
        guard state.mountedProgram != nil else { return }
        let owner = NexaPortableTaskOwner(
            declarationOwner: mountedInstance == 0 ? UInt64(functionID) : mountedInstance,
            mountedInstance: mountedInstance,
            cancellationScope: cancellationScope
        )
        let (asyncStatus, start) = startAsync(
            functionID: functionID,
            arguments: arguments,
            owner: owner
        )
        if asyncStatus == NEXA_FFI_OK {
            guard let start else {
                publishFailure(.runtime(NEXA_FFI_INVALID_TOKEN))
                return
            }
            if start.task != nil { startAsyncEffectPumpIfNeeded() }
            return
        }
        guard asyncStatus == NEXA_FFI_NOT_ASYNC else {
            publishFailure(.runtime(asyncStatus))
            return
        }

        let (status, _) = runtime.invoke(functionID: functionID, arguments: arguments)
        guard status == NEXA_FFI_OK else {
            publishFailure(.runtime(status))
            return
        }
        _ = refresh()
        // Synchronous entries cannot suspend, but they may have
        // spawned children whose effects are drained at the next
        // poll; kick the pump so they are driven to completion.
        startAsyncEffectPumpIfNeeded()
    }

    /// Starts a typed asynchronous action on the same MainActor runtime used
    /// by render/session mutation. Successful starts commit VM state, so the
    /// observable render snapshot is refreshed before returning to the host.
    func startAsync(
        functionID: UInt32,
        arguments: [NexaPortableAsyncValue],
        owner: NexaPortableTaskOwner
    ) -> (NexaFfiStatus, NexaPortableAsyncStart?) {
        let (status, start) = runtime.startAsync(
            functionID: functionID,
            arguments: arguments,
            owner: owner
        )
        guard status == NEXA_FFI_OK, let start else {
            if status != NEXA_FFI_OK, status != NEXA_FFI_NOT_ASYNC {
                publishFailure(.runtime(status))
            }
            return (status, start)
        }
        if let task = start.task { asyncTasks.insert(task) }
        _ = refresh()
        return (status, start)
    }

    private func startAsyncEffectPumpIfNeeded() {
        guard asyncEffectPump == nil else { return }
        asyncEffectPump = Task { [weak self] in
            guard let self else { return }
            await self.drainAsyncEffects()
        }
    }

    private func drainAsyncEffects() async {
        defer { asyncEffectPump = nil }
        while !Task.isCancelled {
            switch await serviceNextAsyncEffect() {
            case .resumed, .cancelled:
                continue
            case .empty:
                if asyncTasks.count > awaitingScreens.count {
                    // A suspended task without a queued host effect cannot
                    // make progress; retire it instead of leaving the runtime
                    // permanently busy and blocking future activation.
                    _ = cancelAllAsyncTasks()
                    publishFailure(.runtime(NEXA_FFI_INVALID_TOKEN))
                }
                return
            case let .failed(status):
                _ = cancelAllAsyncTasks()
                publishFailure(.runtime(status))
                return
            }
        }
    }

    /// Polls the native effect queue without leaving MainActor ownership of
    /// the runtime handle. Effect execution itself belongs to the host.
    func pollAsyncEffect() -> NexaPortableAsyncPollResult {
        let result = runtime.pollAsyncEffect()
        if case let .invalidRecord(cancelledTask?) = result {
            asyncTasks.remove(cancelledTask)
        }
        return result
    }

    /// Services one queued built-in effect. The trusted Time.sleep operation
    /// runs in a detached task, while poll/resume and VM state publication stay
    /// serialized on MainActor. The session's central pump calls this after an
    /// async entry starts and continues until the queue is empty.
    func serviceNextAsyncEffect(
        sleep: @escaping @Sendable (Int64) async throws -> Void = { milliseconds in
            try await Task.sleep(nanoseconds: UInt64(milliseconds) * 1_000_000)
        }
    ) async -> NexaPortableAsyncDispatchResult {
        switch pollAsyncEffect() {
        case .empty:
            return .empty
        case let .failure(status):
            return .failed(status)
        case .invalidRecord:
            return .failed(NEXA_FFI_INVALID_VALUE)
        case let .effect(effect):
            let returnID = nexa_runtime_navigation_return_id_v1(runtime.bindingHandle, effect.capabilityID)
            if returnID != 0 {
                guard case let .i64(id)? = effect.arguments.first, let destination = UInt64(exactly: id),
                      state.mountedProgram?.app.screens.contains(where: { $0.id == destination }) == true else {
                    return .failed(NEXA_FFI_INVALID_VALUE)
                }
                awaitingScreens.append(AwaitingScreen(token: effect.token, returnID: returnID,
                    depth: navigationPath.count + 1, parameters: effect.arguments.dropFirst()))
                navigationPath.append(destination)
                return .resumed(taskCompleted: false)
            }
            let grant = NexaPortableCapabilityGrant.timeSleep
            if effect.capabilityID == grant.capabilityID {
                guard effect.interruptible == grant.interruptible,
                      effect.idempotent == grant.idempotent,
                      effect.arguments.count == 1,
                      case let .i64(milliseconds) = effect.arguments[0],
                      milliseconds >= 0,
                      UInt64(milliseconds) <= UInt64.max / 1_000_000 else {
                    let (status, _) = resumeAsync(effect: effect, completion: .failure(1))
                    return .failed(status == NEXA_FFI_VM_FAILURE ? status : NEXA_FFI_INVALID_VALUE)
                }

                let waitTask = Task.detached {
                    try await sleep(milliseconds)
                }
                let task = taskToken(for: effect.token)
                asyncTasks.insert(task)
                hostSleepTasks[task] = waitTask
                defer { hostSleepTasks.removeValue(forKey: task) }
                do {
                    try await withTaskCancellationHandler {
                        try await waitTask.value
                    } onCancel: {
                        waitTask.cancel()
                    }
                } catch {
                    if !asyncTasks.contains(task) { return .cancelled }
                    if Task.isCancelled || waitTask.isCancelled {
                        let status = cancelAsync(task: task)
                        return status == NEXA_FFI_OK ? .cancelled : .failed(status)
                    }
                    let (status, _) = resumeAsync(effect: effect, completion: .failure(1))
                    return .failed(status)
                }

                guard asyncTasks.contains(task) else { return .cancelled }
                guard !Task.isCancelled else {
                    let status = cancelAsync(task: task)
                    return status == NEXA_FFI_OK ? .cancelled : .failed(status)
                }
                let (status, completed) = resumeAsync(effect: effect, completion: .void)
                guard status == NEXA_FFI_OK, let completed else { return .failed(status) }
                return .resumed(taskCompleted: completed)
            }

            let completion = await executeExtendedAsyncEffect(effect)
            let (status, completed) = runtime.resumeGeneric(effect.token, completion)
            if status == NEXA_FFI_OK {
                if completed { asyncTasks.remove(taskToken(for: effect.token)) }
                _ = refresh()
                return .resumed(taskCompleted: completed)
            }
            if status == NEXA_FFI_VM_FAILURE {
                asyncTasks.remove(taskToken(for: effect.token))
                publishFailure(.runtime(status))
            } else {
                publishFailure(.runtime(status))
            }
            return .failed(status)
        }
    }

    private func executeExtendedAsyncEffect(_ effect: NexaPortableAsyncEffect) async -> NexaGenericCompletion {
        let capID = effect.capabilityID
        let args = effect.arguments
        if let custom = customAsyncEffectHandler, let handled = await custom(effect) {
            return handled
        }
        switch capID {
        case nexaStableCapabilityID32("nexa.core.file.read-text"):
            guard case let .utf8(path)? = args.first else { return .failure("invalid path") }
            do {
                let text = try String(contentsOfFile: path, encoding: .utf8)
                return .value(.utf8(text))
            } catch {
                return .failure(error.localizedDescription)
            }
        case nexaStableCapabilityID32("nexa.core.file.read-bytes"):
            guard case let .utf8(path)? = args.first else { return .failure("invalid path") }
            do {
                let data = try Data(contentsOf: URL(fileURLWithPath: path))
                return .value(.bytes(data))
            } catch {
                return .failure(error.localizedDescription)
            }
        case nexaStableCapabilityID32("nexa.core.file.write-text"):
            guard args.count >= 2, case let .utf8(path) = args[0], case let .utf8(contents) = args[1] else {
                return .failure("invalid writeText arguments")
            }
            do {
                let url = URL(fileURLWithPath: path)
                try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try contents.write(to: url, atomically: true, encoding: .utf8)
                return .value(.bool(true))
            } catch {
                return .failure(error.localizedDescription)
            }
        case nexaStableCapabilityID32("nexa.core.file.write-bytes"):
            guard args.count >= 2, case let .utf8(path) = args[0], case let .bytes(data) = args[1] else {
                return .failure("invalid writeBytes arguments")
            }
            do {
                let url = URL(fileURLWithPath: path)
                try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: url, options: .atomic)
                return .value(.bool(true))
            } catch {
                return .failure(error.localizedDescription)
            }
        case nexaStableCapabilityID32("nexa.core.file.delete"):
            guard case let .utf8(path)? = args.first else { return .failure("invalid path") }
            let existed = FileManager.default.fileExists(atPath: path)
            if !existed { return .value(.bool(false)) }
            do {
                try FileManager.default.removeItem(atPath: path)
                return .value(.bool(true))
            } catch {
                return .failure(error.localizedDescription)
            }
        case nexaStableCapabilityID32("nexa.core.permissions.status"),
             nexaStableCapabilityID32("nexa.core.permissions.request"):
            guard args.count >= 2, case let .i64(rawTypeID) = args[1], let typeID = UInt32(exactly: rawTypeID) else {
                return .failure("invalid permissions arguments")
            }
            // Variant 0 = PermissionStatus.granted
            return .value(.enumValue(typeID: typeID, variant: 0))
        case nexaStableCapabilityID32("nexa.core.secure-storage.get"):
            guard args.count >= 2, case let .utf8(key) = args[0] else { return .failure("invalid key") }
            let scope = if case let .utf8(s) = args[1] { s } else { "" }
            let stored = secureStorage["\(scope)::\(key)"]
            return .value(.optional(stored.map(NexaPortableTLV.utf8)))
        case nexaStableCapabilityID32("nexa.core.secure-storage.set"):
            guard args.count >= 3, case let .utf8(key) = args[0], case let .utf8(val) = args[1] else {
                return .failure("invalid secure-storage.set arguments")
            }
            let scope = if case let .utf8(s) = args[2] { s } else { "" }
            secureStorage["\(scope)::\(key)"] = val
            return .void
        case nexaStableCapabilityID32("nexa.core.secure-storage.delete"):
            guard args.count >= 2, case let .utf8(key) = args[0] else { return .failure("invalid key") }
            let scope = if case let .utf8(s) = args[1] { s } else { "" }
            secureStorage.removeValue(forKey: "\(scope)::\(key)")
            return .void
        case nexaStableCapabilityID32("nexa.core.secure-storage.clear"):
            if let first = args.first, case let .utf8(scope) = first, !scope.isEmpty {
                let prefix = "\(scope)::"
                secureStorage.keys.filter { $0.hasPrefix(prefix) }.forEach { secureStorage.removeValue(forKey: $0) }
            } else {
                secureStorage.removeAll()
            }
            return .void
        case nexaStableCapabilityID32("nexa.core.app-icon.set"):
            return .void
        case nexaStableCapabilityID32("nexa.core.network.fetch"):
            return await performNetworkFetch(args: args, destinationPath: nil)
        case nexaStableCapabilityID32("nexa.core.network.download"):
            guard case let .utf8(dest)? = args.first else { return .failure("invalid download path") }
            return await performNetworkFetch(args: Array(args.dropFirst()), destinationPath: dest)
        default:
            return .failure("unsupported async capability \(capID)")
        }
    }

    private func performNetworkFetch(args: [NexaPortableAsyncValue], destinationPath: String?) async -> NexaGenericCompletion {
        guard args.count >= 11,
              case let .utf8(urlString) = args[0],
              let url = URL(string: urlString),
              case let .utf8(method) = args[1],
              case let .i64(rawNetID) = args[args.count - 2],
              let netTypeID = UInt32(exactly: rawNetID),
              case let .i64(rawPairID) = args[args.count - 1],
              let pairTypeID = UInt32(exactly: rawPairID) else {
            return .failure("invalid Network request arguments")
        }
        var request = URLRequest(url: url)
        request.httpMethod = method.isEmpty ? "GET" : method
        switch args[3] {
        case let .i32(ms) where ms > 0: request.timeoutInterval = Double(ms) / 1000.0
        case let .i64(ms) where ms > 0: request.timeoutInterval = Double(ms) / 1000.0
        case let .f64(ms) where ms > 0: request.timeoutInterval = ms / 1000.0
        default: break
        }
        if case let .composite(headerList) = args[2], case let .list(items) = headerList {
            for item in items {
                if case let .record(_, fields) = item,
                   fields.count == 2,
                   case let .utf8(k) = fields[0],
                   case let .utf8(v) = fields[1] {
                    request.setValue(v, forHTTPHeaderField: k)
                }
            }
        }
        if case let .utf8(body) = args[8], !body.isEmpty {
            request.httpBody = body.data(using: .utf8)
        }
        do {
            let (data, response) = try await URLSession.shared.data(for: request)
            let http = response as? HTTPURLResponse
            let statusCode = Int32(http?.statusCode ?? 200)
            var headers: [(String, String)] = []
            if let fields = http?.allHeaderFields {
                for (k, v) in fields {
                    headers.append((String(describing: k), String(describing: v)))
                }
            }
            if let destinationPath {
                let fileURL = URL(fileURLWithPath: destinationPath)
                try FileManager.default.createDirectory(at: fileURL.deletingLastPathComponent(), withIntermediateDirectories: true)
                try data.write(to: fileURL, options: .atomic)
                return .value(.networkResponse(
                    typeID: netTypeID,
                    pairTypeID: pairTypeID,
                    statusCode: statusCode,
                    body: destinationPath,
                    headers: headers
                ))
            }
            let bodyText = String(data: data, encoding: .utf8) ?? data.base64EncodedString()
            return .value(.networkResponse(
                typeID: netTypeID,
                pairTypeID: pairTypeID,
                statusCode: statusCode,
                body: bodyText,
                headers: headers
            ))
        } catch {
            return .failure(error.localizedDescription)
        }
    }

    /// Resumes one polled effect. State publication remains serialized with
    /// normal rendering and binding updates on MainActor.
    func resumeAsync(
        effect: NexaPortableAsyncEffect,
        completion: NexaPortableAsyncCompletion
    ) -> (NexaFfiStatus, Bool?) {
        let (status, completed) = runtime.resumeAsync(effect: effect, completion: completion)
        if status == NEXA_FFI_OK {
            if completed == true { asyncTasks.remove(taskToken(for: effect.token)) }
            _ = refresh()
        } else if status == NEXA_FFI_VM_FAILURE {
            // The FFI consumes a delivered request when its VM continuation
            // terminates with a host or execution failure.
            asyncTasks.remove(taskToken(for: effect.token))
            publishFailure(.runtime(status))
        } else {
            publishFailure(.runtime(status))
        }
        return (status, completed)
    }

    @discardableResult
    func cancelAsync(task: NexaPortableAsyncTaskToken) -> NexaFfiStatus {
        let status = runtime.cancelAsync(task: task)
        if status == NEXA_FFI_OK {
            asyncTasks.remove(task)
            awaitingScreens.removeAll { taskToken(for: $0.token) == task }
            hostSleepTasks.removeValue(forKey: task)?.cancel()
        } else {
            publishFailure(.runtime(status))
        }
        return status
    }

    /// Cancels each continuation owned by this session before a host-driven
    /// lifecycle transition. Failed cancellations stay tracked for a retry;
    /// delivered host effects cannot be undone.
    @discardableResult
    func cancelAllAsyncTasks() -> Bool {
        var allCancelled = true
        var remaining = Set<NexaPortableAsyncTaskToken>()
        for task in Array(asyncTasks) {
            if cancelAsync(task: task) != NEXA_FFI_OK {
                allCancelled = false
                remaining.insert(task)
            }
        }
        asyncTasks.formUnion(remaining)
        return allCancelled
    }

    /// Re-decodes a consistent snapshot from the active runtime. This is also
    /// the entry point a host can use after another accepted update path.
    /// Value-only refreshes reuse the same observable store, so unchanged
    /// identities keep their boxes and only changed entries publish.
    @discardableResult
    func refresh() -> Bool {
        guard drainNavigation() else { return false }
        if let mounted = state.mountedProgram, mounted.generation == runtime.generation,
           mounted.bindings.isOwned(by: runtime), let snapshot = runtime.stateSnapshot(),
           mounted.bindings.updateState(snapshot.values, keys: mounted.stateBindings) {
            state = .init(mountedProgram: .init(app: mounted.app, generation: mounted.generation,
                stateRevision: snapshot.stateRevision, bindings: mounted.bindings, stateBindings: mounted.stateBindings,
                stateIdentityBindings: mounted.stateIdentityBindings, stateValues: snapshot.values,
                resourceDescriptors: mounted.resourceDescriptors), failure: nil)
            return true
        }
        switch runtime.decodedProgramSnapshot() {
        case let .decoded(decoded):
            let bindings = activeBindings.flatMap { $0.isOwned(by: runtime) ? $0 : nil }
                ?? runtime.makeBindingStore()
            activeBindings = bindings
            bindings.replaceSnapshot(decoded.initialBindings)
            bindings.replaceStateSnapshot(decoded.stateValues)
            state = NexaPortableRuntimeSessionState(
                mountedProgram: NexaPortableMountedProgram(
                    app: decoded.app,
                    generation: decoded.generation,
                    stateRevision: decoded.stateRevision,
                    bindings: bindings,
                    stateBindings: decoded.stateBindings,
                    stateIdentityBindings: decoded.stateIdentityBindings,
                    stateValues: decoded.stateValues,
                    resourceDescriptors: decoded.resourceDescriptors
                ),
                failure: nil
            )
            return true
        case let .runtimeFailure(status):
            publishFailure(.runtime(status))
            return false
        case .invalidProgram:
            publishFailure(.invalidProgram)
            return false
        }
    }

    /// Safely prepares and activates a live ProgramDelta candidate. Rust
    /// verifies the delta and transfers compatible VM state into an isolated
    /// runtime first. The native decoder and binding projection are then
    /// prepared from that candidate. The active runtime and mounted snapshot
    /// change only after every preparation step succeeds.
    @discardableResult
    func activateLive(delta: Data) -> Bool {
        guard pendingLiveActivation == nil else { return false }
        guard state.mountedProgram != nil else {
            publishFailure(.invalidProgram)
            return false
        }
        guard !delta.isEmpty, delta.count <= nexaPortableMaximumDeltaBytes else {
            publishFailure(.runtime(NEXA_FFI_INVALID_COUNT))
            return false
        }
        let (status, candidate) = runtime.fork(delta: delta)
        guard status == NEXA_FFI_OK, let candidate else {
            publishFailure(status == NEXA_FFI_OK ? .invalidProgram : .runtime(status))
            return false
        }

        let decoded: NexaPortableDecodedProgram
        switch candidate.decodedProgramSnapshot() {
        case let .decoded(value):
            decoded = value
        case let .runtimeFailure(candidateStatus):
            publishFailure(.runtime(candidateStatus))
            return false
        case .invalidProgram:
            publishFailure(.invalidProgram)
            return false
        }

        let (expectedGeneration, generationOverflow) = runtime.generation.addingReportingOverflow(1)
        guard !generationOverflow,
              decoded.generation == expectedGeneration,
              decoded.stateRevision == 0 else {
            publishFailure(.invalidProgram)
            return false
        }

        let candidateBindings = candidate.makeBindingStore()
        candidateBindings.replaceSnapshot(decoded.initialBindings)
        // A provisional mount must not mutate the runtime it could roll back to.
        candidateBindings.replaceStateSnapshot(decoded.stateValues)
        let candidateMount = NexaPortableMountedProgram(
            app: decoded.app,
            generation: decoded.generation,
            stateRevision: decoded.stateRevision,
            bindings: candidateBindings,
            stateBindings: decoded.stateBindings,
            stateIdentityBindings: decoded.stateIdentityBindings,
            stateValues: decoded.stateValues,
            resourceDescriptors: decoded.resourceDescriptors
        )

        // Validate the decoded native tree and run any host preparation
        // entirely on the candidate. Nothing below this point mutates the
        // active session until the final two assignments, so a throw here
        // (or in the hook) leaves the old handle, tree, and state in place;
        // the local candidate and its binding store release the fork handle
        // when this scope exits.
        do {
            try Self.validateMount(candidateMount)
            if let mountPreparation { try mountPreparation(candidateMount) }
        } catch {
            publishFailure(.nativePreparationFailed)
            return false
        }

        // Retain the previous runtime and model as the last-known-good until
        // the caller confirms candidate health or explicitly rolls it back.
        let previousRuntime = runtime
        pendingLiveActivation = NexaPortablePendingLiveActivation(
            lastKnownGoodRuntime: previousRuntime,
            lastKnownGoodState: state
        )
        runtime = candidate
        activeBindings = candidateBindings
        state = NexaPortableRuntimeSessionState(
            mountedProgram: candidateMount,
            failure: nil
        )
        return true
    }

    /// Checks the structural invariants a decoded native program must satisfy
    /// before it may replace a mounted tree.
    static func validateMount(_ mount: NexaPortableMountedProgram) throws {
        let program = mount.app
        guard !program.screens.isEmpty,
              program.screens.contains(where: { $0.id == program.initialScreen }) else {
            throw NexaPortableMountError.invalidProgram
        }
        var screenIDs = Set<UInt64>()
        for screen in program.screens {
            guard screenIDs.insert(screen.id).inserted else {
                throw NexaPortableMountError.invalidProgram
            }
            try validateNode(screen.content)
        }
    }

    private static func validateNode(_ node: NexaPortableNode) throws {
        switch node {
        case .text, .button, .navigate:
            return
        case let .navigateLabel(_, label, _):
            try validateNode(label)
        case let .image(_, _, _, _, _, _, _, placeholder):
            if let placeholder { try validateNode(placeholder) }
        case let .column(_, _, children), let .row(_, _, children), let .stack(_, children):
            for child in children { try validateNode(child) }
        case let .styled(_, _, child), let .branch(_, _, child), let .componentRef(_, _, child):
            try validateNode(child)
        case let .virtualizedCount(_, _, rowTemplate, _):
            try validateNode(rowTemplate)
        case let .virtualizedSections(_, _, _, headerTemplates, rowTemplate):
            for header in headerTemplates { try validateNode(header) }
            try validateNode(rowTemplate)
        }
    }

    /// Releases the in-memory last-known-good runtime after the host has
    /// explicitly confirmed the active live candidate is healthy.
    @discardableResult
    func confirmLiveActivationHealthy() -> Bool {
        guard pendingLiveActivation != nil else {
            publishFailure(.noPendingLiveActivation)
            return false
        }
        guard case nil = state.failure else { return false }
        pendingLiveActivation = nil
        return true
    }

    /// Restores the retained last-known-good runtime after fully decoding its
    /// current snapshot. If restoration fails, the candidate stays active and
    /// the pending rollback remains available for another attempt.
    @discardableResult
    func rollbackLiveActivation() -> Bool {
        guard let pending = pendingLiveActivation else {
            publishFailure(.noPendingLiveActivation)
            return false
        }

        let lastKnownGood = pending.lastKnownGoodRuntime
        let decoded: NexaPortableDecodedProgram
        switch lastKnownGood.decodedProgramSnapshot() {
        case let .decoded(value):
            decoded = value
        case let .runtimeFailure(status):
            publishFailure(.runtime(status))
            return false
        case .invalidProgram:
            publishFailure(.invalidProgram)
            return false
        }

        guard let previousMount = pending.lastKnownGoodState.mountedProgram,
              decoded.generation == previousMount.generation,
              decoded.stateRevision == previousMount.stateRevision else {
            publishFailure(.invalidProgram)
            return false
        }

        let restoredBindings = (pending.lastKnownGoodState.mountedProgram?.bindings)
            .flatMap { $0.isOwned(by: lastKnownGood) ? $0 : nil }
            ?? lastKnownGood.makeBindingStore()
        restoredBindings.replaceSnapshot(decoded.initialBindings)
        restoredBindings.replaceStateSnapshot(decoded.stateValues)
        let restoredMount = NexaPortableMountedProgram(
            app: decoded.app,
            generation: decoded.generation,
            stateRevision: decoded.stateRevision,
            bindings: restoredBindings,
            stateBindings: decoded.stateBindings,
            stateIdentityBindings: decoded.stateIdentityBindings,
            stateValues: decoded.stateValues,
            resourceDescriptors: decoded.resourceDescriptors
        )
        let candidateRuntime = runtime
        runtime = lastKnownGood
        activeBindings = restoredBindings
        pendingLiveActivation = nil
        state = NexaPortableRuntimeSessionState(
            mountedProgram: restoredMount,
            failure: nil
        )
        withExtendedLifetime(candidateRuntime) {}
        return true
    }

    private func publishFailure(_ failure: NexaPortableSessionFailure) {
        state = NexaPortableRuntimeSessionState(
            mountedProgram: state.mountedProgram,
            failure: failure
        )
    }

    private func taskToken(for effect: NexaPortableAsyncEffectToken) -> NexaPortableAsyncTaskToken {
        NexaPortableAsyncTaskToken(
            runtimeInstance: effect.runtimeInstance,
            generation: effect.generation,
            taskID: effect.taskID
        )
    }
}

/// Mounts a runtime-backed portable program using the same typed renderer as
/// the in-memory fixture host.
struct NexaPortableRuntimeHost: View {
    @ObservedObject var session: NexaPortableRuntimeSession
    var onMounted: (() -> Void)? = nil

    private struct MountTaskIdentity: Hashable {
        let owner: ObjectIdentifier
        let generation: UInt64
    }

    var body: some View {
        if let mounted = session.state.mountedProgram {
            NexaPortableAppHost(
                program: mounted.app,
                bindings: mounted.bindings,
                initialPath: session.initialNavigationPath,
                sessionPath: Binding(get: { session.navigationPath }, set: session.replaceNavigationPath),
                dispatch: { functionID, mountedInstance, cancellationScope in
                    session.dispatch(
                        functionID: functionID,
                        mountedInstance: mountedInstance,
                        cancellationScope: cancellationScope
                    )
                },
                dispatchWithArguments: { functionID, mountedInstance, cancellationScope, arguments in
                    session.dispatch(
                        functionID: functionID,
                        mountedInstance: mountedInstance,
                        cancellationScope: cancellationScope,
                        arguments: arguments
                    )
                }
            )
            .environment(\.nexaPortableContentCatalogs, session.contentCatalogResolver)
            // Two sessions may publish the same generation. Only a task
            // bound to this owner and generation may report it mounted.
            .task(id: MountTaskIdentity(owner: ObjectIdentifier(session), generation: mounted.generation)) {
                guard !Task.isCancelled,
                      session.state.mountedProgram?.generation == mounted.generation else { return }
                onMounted?()
            }
        } else {
            NexaPortableNativePrimitives.text("Portable app unavailable.")
        }
    }
}
