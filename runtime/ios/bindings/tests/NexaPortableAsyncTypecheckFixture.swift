import Foundation
import NexaRuntimeFFI

@MainActor
func typecheckNexaPortableAsyncBoundary(_ runtime: NexaPortableRuntime) {
    let sleepGrant = NexaPortableCapabilityGrant.timeSleep
    precondition(sleepGrant.capabilityID == 1_689_796_146)
    precondition(sleepGrant.stableID == "nexa.core.time.sleep")
    precondition(sleepGrant.abiVersion == 1)
    precondition(sleepGrant.argumentTypes == [.i64])
    precondition(sleepGrant.resultType == nil)
    precondition(sleepGrant.interruptible && !sleepGrant.idempotent)
    _ = runtime.defineCapability(sleepGrant)

    let grant = NexaPortableCapabilityGrant(
        capabilityID: 8,
        stableID: "fixture.lookup",
        abiVersion: 1,
        argumentTypes: [.utf8],
        resultType: .bytes,
        interruptible: true,
        idempotent: false
    )
    _ = runtime.defineCapability(grant)

    let owner = NexaPortableTaskOwner(
        declarationOwner: 1,
        mountedInstance: 2,
        cancellationScope: 3
    )
    let (startStatus, start) = runtime.startAsync(
        functionID: 12,
        arguments: [.utf8("key")],
        owner: owner
    )
    if startStatus == NEXA_FFI_OK, let task = start?.task {
        _ = runtime.cancelAsync(task: task)
    }

    switch runtime.pollAsyncEffect() {
    case let .effect(effect):
        _ = runtime.resumeAsync(effect: effect, completion: .value(.bytes(Data([1, 2, 3]))))
    case .empty, .failure, .invalidRecord(cancelledTask: _):
        break
    }
}

@MainActor
func typecheckNexaPortableAsyncEffectDispatcher(_ session: NexaPortableRuntimeSession) async {
    session.dispatch(functionID: 12, mountedInstance: 2, cancellationScope: 3)
    let dispatcher = Task {
        await session.serviceNextAsyncEffect { milliseconds in
            precondition(milliseconds >= 0)
            try await Task.sleep(nanoseconds: UInt64(milliseconds) * 1_000_000)
        }
    }
    _ = session.cancelAllAsyncTasks()
    _ = await dispatcher.value
}

@MainActor
func typecheckNexaPortableTimeSleepLoad(
    _ runtime: NexaPortableRuntime,
    program: Data,
    generation: UInt64
) -> NexaPortableBuiltInLoadResult {
    runtime.loadProgramWithTimeSleepCapability(program, generation: generation)
}

@MainActor
func typecheckNexaPortableStartup(program: Data) -> NexaPortableBootstrapResult {
    NexaPortableRuntimeBootstrap.open(program: program)
}
