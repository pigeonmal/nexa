import Foundation
import NexaRuntimeFFI

enum NexaPortableDecodeResult {
    case decoded(NexaPortableDecodedProgram)
    case runtimeFailure(NexaFfiStatus)
    case invalidProgram
}

/// Owns the Rust portable runtime for one native host lifetime.
@MainActor
final class NexaPortableRuntime {
    private let handleOwner: NexaPortableRuntimeHandle
    private var handle: OpaquePointer { handleOwner.pointer }
    private(set) var generation: UInt64
    private(set) var revision: UInt64 = 0
    private(set) var stateRevision: UInt64 = 0

    /// Borrowed by a binding store that retains this runtime as its owner.
    var bindingHandle: OpaquePointer { handle }

    /// Creates a native binding adapter tied to this runtime's current
    /// generation. The adapter retains this runtime so the Rust handle stays
    /// alive for any SwiftUI view that still holds the store during a swap.
    func makeBindingStore() -> NexaPortableBindingStore {
        NexaPortableBindingStore(runtime: self)
    }

    init?(initialGeneration: UInt64 = 0) {
        guard let handle = nexa_runtime_create_v1(initialGeneration) else { return nil }
        self.handleOwner = NexaPortableRuntimeHandle(pointer: handle)
        self.generation = initialGeneration
    }

    private init(
        ownedHandle: OpaquePointer,
        generation: UInt64,
        revision: UInt64,
        stateRevision: UInt64
    ) {
        handleOwner = NexaPortableRuntimeHandle(pointer: ownedHandle)
        self.generation = generation
        self.revision = revision
        self.stateRevision = stateRevision
    }

    /// Rust decodes and verifies the whole NXB and commits only a valid,
    /// strictly newer generation.
    func load(
        _ program: Data,
        generation next: UInt64,
        revision nextRevision: UInt64 = 0
    ) -> NexaFfiStatus {
        guard let length = UInt32(exactly: program.count) else { return NEXA_FFI_INVALID_COUNT }
        let status = program.withUnsafeBytes { buffer in
            nexa_runtime_load_program_at_revision_v1(
                handle,
                buffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
                length,
                next,
                nextRevision
            )
        }
        if status == NEXA_FFI_OK {
            generation = next
            revision = nextRevision
            stateRevision = 0
        }
        return status
    }

    /// Registers the trusted `Time.sleep` grant before decoding or activating
    /// an async program. A failed grant never calls `load`.
    func loadProgramWithTimeSleepCapability(
        _ program: Data,
        generation next: UInt64,
        revision nextRevision: UInt64 = 0
    ) -> NexaPortableBuiltInLoadResult {
        let navigation = nexa_runtime_enable_navigation_v1(handle)
        guard navigation == NEXA_FFI_OK else { return .registrationFailed(navigation) }
        let registrationStatus = defineCapability(.timeSleep)
        guard registrationStatus == NEXA_FFI_OK else {
            return .registrationFailed(registrationStatus)
        }
        return .loadResult(load(program, generation: next, revision: nextRevision))
    }

    /// Applies a bounded, typed NXPD frame. Rust checks both the active
    /// generation and consecutive patch revision before replacing the VM.
    func apply(delta: Data) -> NexaFfiStatus {
        guard let length = UInt32(exactly: delta.count), generation < UInt64.max else {
            return NEXA_FFI_INVALID_COUNT
        }
        let status = delta.withUnsafeBytes { buffer in
            nexa_runtime_apply_program_delta_v1(
                handle,
                buffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
                length,
                generation
            )
        }
        if status == NEXA_FFI_OK {
            generation += 1
            stateRevision = 0
            let (revisionStatus, value) = programRevision()
            if revisionStatus == NEXA_FFI_OK, let value { revision = value }
        }
        return status
    }

    func programRevision() -> (NexaFfiStatus, UInt64?) {
        var value: UInt64 = 0
        let status = nexa_runtime_program_revision_v1(handle, &value)
        return (status, status == NEXA_FFI_OK ? value : nil)
    }

    func programInfo() -> (NexaFfiStatus, NexaRuntimeProgramInfo?) {
        var info = NexaRuntimeProgramInfo()
        let status = nexa_runtime_program_info_v1(handle, &info)
        return (status, status == NEXA_FFI_OK ? info : nil)
    }

    func appIdentity() -> (NexaFfiStatus, String?) {
        var required: UInt32 = 0
        let first = nexa_runtime_copy_app_identity_v1(handle, nil, 0, &required)
        guard first == NEXA_FFI_BUFFER_TOO_SMALL || (first == NEXA_FFI_OK && required == 0) else {
            return (first, nil)
        }
        var bytes = [UInt8](repeating: 0, count: Int(required))
        let status = bytes.withUnsafeMutableBufferPointer { output in
            nexa_runtime_copy_app_identity_v1(handle, output.baseAddress, required, &required)
        }
        guard status == NEXA_FFI_OK else { return (status, nil) }
        return (status, String(decoding: bytes, as: UTF8.self))
    }

    /// Executes one zero-argument VM entry point. A short first buffer does
    /// not commit VM state, so the retry remains one visible invocation.
    func invoke(functionID: UInt32) -> (NexaFfiStatus, NexaPortableBindingValue?) {
        invoke(functionID: functionID, arguments: [])
    }

    /// Executes one synchronous VM entry point with typed scalar arguments.
    func invoke(functionID: UInt32, arguments: [NexaPortableAsyncValue]) -> (NexaFfiStatus, NexaPortableBindingValue?) {
        guard stateRevision < UInt64.max,
              let argumentCount = UInt32(exactly: arguments.count),
              arguments.count <= 256 else {
            return (NEXA_FFI_INVALID_COUNT, nil)
        }
        if arguments.isEmpty {
            var required: UInt32 = 0
            var result = NexaVmResult()
            let first = nexa_runtime_invoke_v1(handle, functionID, &result, nil, 0, &required)
            if first == NEXA_FFI_OK {
                stateRevision += 1
                return (first, decode(result, bytes: []))
            }
            guard first == NEXA_FFI_BUFFER_TOO_SMALL else { return (first, nil) }

            var bytes = [UInt8](repeating: 0, count: Int(required))
            let status = bytes.withUnsafeMutableBufferPointer { output in
                nexa_runtime_invoke_v1(handle, functionID, &result, output.baseAddress, required, &required)
            }
            guard status == NEXA_FFI_OK else { return (status, nil) }
            stateRevision += 1
            return (status, decode(result, bytes: bytes))
        }
        guard let output = withNexaPortableAsyncValues(arguments, { records -> (NexaFfiStatus, NexaPortableBindingValue?) in
            var required: UInt32 = 0
            var result = NexaVmResult()
            let first = nexa_runtime_invoke_args_v1(handle, functionID, records.baseAddress, argumentCount, &result, nil, 0, &required)
            if first == NEXA_FFI_OK {
                stateRevision += 1
                return (first, decode(result, bytes: []))
            }
            guard first == NEXA_FFI_BUFFER_TOO_SMALL else { return (first, nil) }
            var bytes = [UInt8](repeating: 0, count: Int(required))
            let status = bytes.withUnsafeMutableBufferPointer { buf in
                nexa_runtime_invoke_args_v1(handle, functionID, records.baseAddress, argumentCount, &result, buf.baseAddress, required, &required)
            }
            guard status == NEXA_FFI_OK else { return (status, nil) }
            stateRevision += 1
            return (status, decode(result, bytes: bytes))
        }) else {
            return (NEXA_FFI_INVALID_COUNT, nil)
        }
        return output
    }

    @discardableResult
    func setSandboxRoot(_ path: String) -> NexaFfiStatus {
        let utf8 = Array(path.utf8)
        return utf8.withUnsafeBufferPointer { buf in
            let slice = NexaByteSlice(data: buf.baseAddress, length: UInt32(buf.count))
            return nexa_runtime_set_sandbox_root_v1(handle, slice)
        }
    }

    @discardableResult
    func setEnvMetrics(
        screenWidth: Double,
        screenHeight: Double,
        isDarkMode: Bool,
        canGoBack: Bool,
        insetTop: Double,
        insetBottom: Double,
        insetLeading: Double,
        insetTrailing: Double
    ) -> NexaFfiStatus {
        nexa_runtime_set_env_metrics_v1(
            handle,
            screenWidth,
            screenHeight,
            isDarkMode ? 1 : 0,
            canGoBack ? 1 : 0,
            insetTop,
            insetBottom,
            insetLeading,
            insetTrailing
        )
    }

    /// Grants one typed native capability before the program is loaded. The
    /// Rust runtime copies the stable ID and argument tags during this call.
    func defineTypedCapability(id: UInt32, stableID: String, abi: UInt32, arguments: [NexaRegisterType],
                               result: NexaRegisterType?, flags: UInt8) -> NexaFfiStatus {
        var args: [UInt8] = [], output: [UInt8] = []
        guard arguments.count <= 256, stableID.utf8.count <= 128 else { return NEXA_FFI_INVALID_COUNT }
        for arg in arguments { arg.encode(to: &args) }
        result?.encode(to: &output)
        guard args.count <= 1024, output.count <= 256 else { return NEXA_FFI_INVALID_COUNT }
        return Array(stableID.utf8).withUnsafeBufferPointer { name in
            args.withUnsafeBufferPointer { input in
                output.withUnsafeBufferPointer { result in
                    nexa_runtime_define_capability_typed_v1(handle, id, name.baseAddress, UInt32(name.count), abi,
                        input.baseAddress, UInt32(input.count), result.baseAddress, UInt32(result.count), flags)
                }
            }
        }
    }

    func pollNavigation() -> (NexaFfiStatus, NexaNavigationEvent?) {
        var required: UInt32 = 0
        let first = nexa_runtime_poll_navigation_event_v1(handle, nil, 0, &required)
        guard first == NEXA_FFI_BUFFER_TOO_SMALL else { return (first, nil) }
        guard required > 32, required <= nexaPortableAsyncMaximumPayloadBytes + 160 else { return (NEXA_FFI_INVALID_COUNT, nil) }
        var bytes = [UInt8](repeating: 0, count: Int(required))
        let status = bytes.withUnsafeMutableBufferPointer {
            nexa_runtime_poll_navigation_event_v1(handle, $0.baseAddress, UInt32($0.count), &required)
        }
        guard status == NEXA_FFI_OK else { return (status, nil) }
        guard let event = NexaNavigationEvent.decode(bytes) else { return (NEXA_FFI_INVALID_VALUE, nil) }
        return (status, event)
    }

    func resumeGeneric(_ token: NexaPortableAsyncEffectToken, _ completion: NexaGenericCompletion) -> (NexaFfiStatus, Bool) {
        let (kind, value) = completion.wire
        guard value.bytes.count <= nexaPortableAsyncMaximumPayloadBytes else { return (NEXA_FFI_INVALID_COUNT, false) }
        var native = NexaEffectTokenV1(runtime_instance: token.runtimeInstance, generation: token.generation,
                                      task_id: token.taskID, request_id: token.requestID)
        var done: UInt8 = 0
        let status = value.bytes.withUnsafeBufferPointer { bytes in
            nexa_runtime_resume_async_generic_v1(handle, &native, kind,
                kind == 0 ? value.tag : 0, kind == 0 ? bytes.baseAddress : nil, kind == 0 ? UInt32(bytes.count) : 0,
                kind >= 2 ? value.tag : 0, kind >= 2 ? bytes.baseAddress : nil, kind >= 2 ? UInt32(bytes.count) : 0, &done)
        }
        if status == NEXA_FFI_OK { stateRevision += 1 }
        return (status, done == 1)
    }

    func defineCapability(_ grant: NexaPortableCapabilityGrant) -> NexaFfiStatus {
        let stableBytes = Array(grant.stableID.utf8)
        let argumentTags = grant.argumentTypes.map(\.rawValue)
        guard !stableBytes.isEmpty,
              stableBytes.count <= 128,
              stableBytes.allSatisfy(isStableCapabilityByte),
              grant.abiVersion > 0,
              argumentTags.count <= 256 else {
            return NEXA_FFI_INVALID_VALUE
        }

        return stableBytes.withUnsafeBufferPointer { stableBuffer in
            argumentTags.withUnsafeBufferPointer { argumentBuffer in
                var native = NexaCapabilityGrantV1()
                native.capability_id = grant.capabilityID
                native.stable_id.data = stableBuffer.baseAddress
                native.stable_id.length = UInt32(stableBuffer.count)
                native.abi_version = grant.abiVersion
                native.argument_tags = argumentBuffer.baseAddress
                native.argument_count = UInt32(argumentBuffer.count)
                native.result_tag = grant.resultType?.rawValue ?? UInt8(NEXA_VALUE_NULL.rawValue)
                native.effect_flags = (grant.interruptible ? 1 : 0) | (grant.idempotent ? 2 : 0)
                native.reserved = (0, 0)
                return nexa_runtime_define_capability_v1(handle, &native)
            }
        }
    }

    /// Starts a verified async entry. All arguments are copied into temporary
    /// C records and their byte slices are valid only for this call.
    func startAsync(
        functionID: UInt32,
        arguments: [NexaPortableAsyncValue],
        owner: NexaPortableTaskOwner
    ) -> (NexaFfiStatus, NexaPortableAsyncStart?) {
        guard stateRevision < UInt64.max,
              let argumentCount = UInt32(exactly: arguments.count),
              arguments.count <= 256 else {
            return (NEXA_FFI_INVALID_COUNT, nil)
        }
        let (payloadBytes, overflow) = arguments.reduce(into: (0, false)) { total, value in
            let size: Int
            switch value {
            case let .utf8(string): size = string.utf8.count
            case let .bytes(data): size = data.count
            default: size = 0
            }
            let (next, didOverflow) = total.0.addingReportingOverflow(size)
            total = (next, total.1 || didOverflow)
        }
        guard !overflow, payloadBytes <= nexaPortableAsyncMaximumPayloadBytes else {
            return (NEXA_FFI_INVALID_COUNT, nil)
        }

        guard let result = withNexaPortableAsyncValues(arguments, { records -> (NexaFfiStatus, NexaPortableAsyncStart?) in
            var nativeOwner = NexaTaskOwnerV1()
            nativeOwner.declaration_owner = owner.declarationOwner
            nativeOwner.mounted_instance = owner.mountedInstance
            nativeOwner.cancellation_scope = owner.cancellationScope
            var task = NexaTaskTokenV1()
            var completed: UInt8 = 0
            let status = nexa_runtime_start_async_v1(
                handle,
                functionID,
                records.baseAddress,
                argumentCount,
                &nativeOwner,
                &task,
                &completed
            )
            guard status == NEXA_FFI_OK else { return (status, nil) }
            stateRevision += 1
            guard completed <= 1 else { return (NEXA_FFI_INVALID_VALUE, nil) }
            if completed == 1 {
                return (status, NexaPortableAsyncStart(completed: true, task: nil))
            }
            guard task.runtime_instance != 0, task.task_id != 0 else {
                return (NEXA_FFI_INVALID_TOKEN, nil)
            }
            return (
                status,
                NexaPortableAsyncStart(
                    completed: false,
                    task: NexaPortableAsyncTaskToken(
                        runtimeInstance: task.runtime_instance,
                        generation: task.generation,
                        taskID: task.task_id
                    )
                )
            )
        }) else {
            return (NEXA_FFI_INVALID_COUNT, nil)
        }
        return result
    }

    /// Pulls one pointer-free NXEF record from Rust's FIFO effect queue.
    func pollAsyncEffect() -> NexaPortableAsyncPollResult {
        var requiredLength: UInt32 = 0
        let first = nexa_runtime_poll_effect_v1(handle, nil, 0, &requiredLength)
        if first == NEXA_FFI_QUEUE_EMPTY { return .empty }
        guard first == NEXA_FFI_BUFFER_TOO_SMALL,
              requiredLength >= nexaPortableAsyncHeaderBytes,
              requiredLength <= nexaPortableAsyncHeaderBytes + nexaPortableAsyncMaximumPayloadBytes else {
            return .failure(first == NEXA_FFI_BUFFER_TOO_SMALL ? NEXA_FFI_INVALID_COUNT : first)
        }

        let expectedLength = requiredLength
        var bytes = [UInt8](repeating: 0, count: Int(requiredLength))
        let status = bytes.withUnsafeMutableBufferPointer { output in
            nexa_runtime_poll_effect_v1(handle, output.baseAddress, requiredLength, &requiredLength)
        }
        guard status == NEXA_FFI_OK else { return .failure(status) }
        let data = Data(bytes)
        guard requiredLength == expectedLength else {
            return .invalidRecord(cancelledTask: cancelMalformedEffect(in: data))
        }
        guard let effect = decodeNexaPortableNXEF(data) else {
            return .invalidRecord(cancelledTask: cancelMalformedEffect(in: data))
        }
        return .effect(effect)
    }

    private func cancelMalformedEffect(in data: Data) -> NexaPortableAsyncTaskToken? {
        guard let task = decodeNexaPortableNXEFTaskToken(data), task.generation == generation,
              cancelAsync(task: task) == NEXA_FFI_OK else {
            return nil
        }
        return task
    }

    /// Delivers a typed host completion. VM state revision advances after any
    /// successful completion, whether the task finishes or yields again.
    func resumeAsync(
        effect: NexaPortableAsyncEffect,
        completion: NexaPortableAsyncCompletion
    ) -> (NexaFfiStatus, Bool?) {
        guard stateRevision < UInt64.max else { return (NEXA_FFI_INVALID_COUNT, nil) }
        guard effect.token.generation == generation else {
            return (NEXA_FFI_INVALID_TOKEN, nil)
        }
        var nativeEffect = NexaEffectTokenV1()
        nativeEffect.runtime_instance = effect.token.runtimeInstance
        nativeEffect.generation = effect.token.generation
        nativeEffect.task_id = effect.token.taskID
        nativeEffect.request_id = effect.token.requestID
        var completed: UInt8 = 0

        let status: NexaFfiStatus
        switch completion {
        case let .value(value):
            guard let result = withNexaPortableAsyncValues([value], { records in
                nexa_runtime_resume_async_v1(
                    handle,
                    &nativeEffect,
                    records.baseAddress,
                    0,
                    &completed
                )
            }) else {
                return (NEXA_FFI_INVALID_COUNT, nil)
            }
            status = result
        case .void:
            status = nexa_runtime_resume_async_v1(
                handle,
                &nativeEffect,
                nil,
                0,
                &completed
            )
        case let .failure(code):
            guard code != 0 else { return (NEXA_FFI_INVALID_VALUE, nil) }
            status = nexa_runtime_resume_async_v1(
                handle,
                &nativeEffect,
                nil,
                code,
                &completed
            )
        }
        guard status == NEXA_FFI_OK else { return (status, nil) }
        stateRevision += 1
        guard completed <= 1 else { return (NEXA_FFI_INVALID_VALUE, nil) }
        return (status, completed == 1)
    }

    /// Whether a tracked task was spawned on the background executor
    /// (ABI 12 `SpawnTaskBackground`); entry tasks report false.
    func taskBackground(task: NexaPortableAsyncTaskToken) -> Bool {
        var background: UInt8 = 0
        let status = nexa_runtime_task_background_v1(handle, task.taskID, &background)
        return status == NEXA_FFI_OK && background == 1
    }

    /// Cancels a pending continuation. Cancellation cannot reverse an effect
    /// that the host already received from `pollAsyncEffect()`.
    func cancelAsync(task: NexaPortableAsyncTaskToken) -> NexaFfiStatus {
        guard task.generation == generation else { return NEXA_FFI_INVALID_TOKEN }
        var nativeTask = NexaTaskTokenV1()
        nativeTask.runtime_instance = task.runtimeInstance
        nativeTask.generation = task.generation
        nativeTask.task_id = task.taskID
        return nexa_runtime_cancel_task_v1(handle, &nativeTask)
    }

    /// Copies the exact verified program and VM values from one generation and
    /// state revision. If another caller changes either token between the size
    /// and copy calls, the operation retries from a fresh info record.
    func stateSnapshot() -> NexaPortableStateSnapshot? {
        var info = NexaRuntimeSnapshotInfo()
        guard nexa_runtime_program_snapshot_info_v1(handle, &info) == NEXA_FFI_OK,
              info.generation == generation, info.state_length <= 16 * 1024 * 1024 else { return nil }
        var data = Data(count: Int(info.state_length))
        let status = data.withUnsafeMutableBytes {
            nexa_runtime_copy_state_snapshot_v1(handle, generation, info.state_revision,
                $0.baseAddress?.assumingMemoryBound(to: UInt8.self), info.state_length)
        }
        guard status == NEXA_FFI_OK, let snapshot = NexaPortableStateSnapshot.decode(data),
              snapshot.generation == generation, snapshot.stateRevision == info.state_revision else { return nil }
        stateRevision = snapshot.stateRevision
        return snapshot
    }

    func snapshot() -> (NexaFfiStatus, NexaPortableRuntimeSnapshot?) {
        var lastRetryStatus = NEXA_FFI_BUFFER_TOO_SMALL
        for _ in 0..<4 {
            var info = NexaRuntimeSnapshotInfo()
            let infoStatus = nexa_runtime_program_snapshot_info_v1(handle, &info)
            guard infoStatus == NEXA_FFI_OK else { return (infoStatus, nil) }
            guard info.program_length <= 64 * 1024 * 1024,
                  info.state_length <= 16 * 1024 * 1024 else {
                return (NEXA_FFI_INVALID_COUNT, nil)
            }

            var program = Data(count: Int(info.program_length))
            var state = Data(count: Int(info.state_length))
            var requiredProgramLength = info.program_length
            var requiredStateLength = info.state_length
            let copyStatus = program.withUnsafeMutableBytes { programBuffer in
                state.withUnsafeMutableBytes { stateBuffer in
                    nexa_runtime_copy_program_snapshot_v1(
                        handle,
                        info.generation,
                        info.state_revision,
                        programBuffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
                        info.program_length,
                        &requiredProgramLength,
                        stateBuffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
                        info.state_length,
                        &requiredStateLength
                    )
                }
            }

            if copyStatus == NEXA_FFI_BUFFER_TOO_SMALL
                || copyStatus == NEXA_FFI_STALE_GENERATION
                || copyStatus == NEXA_FFI_STALE_STATE {
                lastRetryStatus = copyStatus
                continue
            }
            guard copyStatus == NEXA_FFI_OK else { return (copyStatus, nil) }
            guard requiredProgramLength == info.program_length,
                  requiredStateLength == info.state_length,
                  let decodedState = NexaPortableStateSnapshot.decode(state),
                  decodedState.generation == info.generation,
                  decodedState.stateRevision == info.state_revision else {
                return (NEXA_FFI_INVALID_PROGRAM, nil)
            }

            generation = info.generation
            stateRevision = info.state_revision
            return (
                NEXA_FFI_OK,
                NexaPortableRuntimeSnapshot(
                    generation: info.generation,
                    stateRevision: info.state_revision,
                    program: program,
                    state: decodedState
                )
            )
        }
        return (lastRetryStatus, nil)
    }

    /// Copies a consistent Rust snapshot and decodes its supported render tree.
    func decodedProgramSnapshot() -> NexaPortableDecodeResult {
        let (status, snapshot) = self.snapshot()
        guard status == NEXA_FFI_OK, let snapshot else {
            return .runtimeFailure(status)
        }
        do {
            return .decoded(try NexaPortableProgramDecoder.decode(snapshot))
        } catch {
            return .invalidProgram
        }
    }

    /// Builds an isolated runtime candidate. The active runtime remains
    /// untouched; the caller owns the returned handle and swaps it into the
    /// host only after native materialization succeeds.
    func fork(delta: Data) -> (NexaFfiStatus, NexaPortableRuntime?) {
        guard let length = UInt32(exactly: delta.count) else {
            return (NEXA_FFI_INVALID_COUNT, nil)
        }
        var candidate: OpaquePointer?
        let status = delta.withUnsafeBytes { buffer in
            nexa_runtime_fork_program_delta_v1(
                handle,
                buffer.baseAddress?.assumingMemoryBound(to: UInt8.self),
                length,
                generation,
                &candidate
            )
        }
        guard status == NEXA_FFI_OK else { return (status, nil) }
        guard let candidate else { return (NEXA_FFI_INVALID_PROGRAM, nil) }

        var info = NexaRuntimeSnapshotInfo()
        let infoStatus = nexa_runtime_program_snapshot_info_v1(candidate, &info)
        var nextRevision: UInt64 = 0
        let revisionStatus = nexa_runtime_program_revision_v1(candidate, &nextRevision)
        guard infoStatus == NEXA_FFI_OK, revisionStatus == NEXA_FFI_OK else {
            nexa_runtime_destroy_v1(candidate)
            return (infoStatus == NEXA_FFI_OK ? revisionStatus : infoStatus, nil)
        }
        return (
            NEXA_FFI_OK,
            NexaPortableRuntime(
                ownedHandle: candidate,
                generation: info.generation,
                revision: nextRevision,
                stateRevision: info.state_revision
            )
        )
    }

    private func decode(_ result: NexaVmResult, bytes: [UInt8]) -> NexaPortableBindingValue? {
        switch result.value_tag {
        case UInt8(NEXA_VALUE_NULL.rawValue): return .null
        case UInt8(NEXA_VALUE_BOOL.rawValue): return .bool(result.value.boolean_value != 0)
        case UInt8(NEXA_VALUE_I32.rawValue): return .i32(result.value.i32_value)
        case UInt8(NEXA_VALUE_I64.rawValue): return .i64(result.value.i64_value)
        case UInt8(NEXA_VALUE_F64.rawValue): return .f64(result.value.f64_value)
        case UInt8(NEXA_VALUE_UTF8.rawValue): return .utf8(String(decoding: bytes, as: UTF8.self))
        case UInt8(NEXA_VALUE_BYTES.rawValue): return .bytes(Data(bytes))
        default: return nil
        }
    }
}

/// Keeps the immutable native handle alive and destroys it exactly once when
/// the MainActor-owned runtime releases its final reference.
private final class NexaPortableRuntimeHandle: @unchecked Sendable {
    let pointer: OpaquePointer

    init(pointer: OpaquePointer) { self.pointer = pointer }

    deinit { nexa_runtime_destroy_v1(pointer) }
}

private func isStableCapabilityByte(_ byte: UInt8) -> Bool {
    (byte >= 97 && byte <= 122)
        || (byte >= 48 && byte <= 57)
        || byte == 46 || byte == 45 || byte == 95 || byte == 58
}

struct NexaPortableRuntimeSnapshot {
    let generation: UInt64
    let stateRevision: UInt64
    let program: Data
    let state: NexaPortableStateSnapshot
}

