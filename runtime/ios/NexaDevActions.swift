import Foundation
import SwiftUI

private let nexaDevAsyncWhileYieldInterval = 10_000

// Internal action-local metadata lets nested task launches inherit the native
// view that owns them without changing the app or component state scope.
let nexaDevTaskOwnerLocal = "__nexa_task_owner"
let nexaDevTaskIDLocal = "__nexa_task_id"

/// Flow control signal for synchronous Nexa dev action execution loops.
enum NexaDevActionFlow: Equatable {
    case normal
    case `break`
    case `continue`
}

/// Return flow is kept separate from UI actions so interpreted class methods
/// can propagate a value through nested branches and try/catch blocks.
enum NexaDevFunctionFlow {
    case normal
    case returned(Any)
    case `break`
    case `continue`
}

private struct NexaDevTaskPayload: @unchecked Sendable {
    let actions: [Any]
    let scope: String
    let locals: [String: Any]
}

/// Swift's task result must be `Sendable`, while dev runtime values are
/// dynamically typed and are consumed on the main actor.
private struct NexaDevDynamicValue: @unchecked Sendable {
    let value: Any?
}

@MainActor
extension NexaDevStateStore {
    private func resolveCommandStackIdentity(
        _ requested: String?,
        locals: [String: Any],
        scope: String
    ) -> String? {
        let current = resolveNavigatorId(
            stackIdentity: locals["__nexa_navigation_stack_identity"] as? String,
            locals: locals,
            scope: scope
        )
        guard requested == nil || requested?.isEmpty == true || requested == "app/root" else {
            return requested
        }
        return current.isEmpty ? nil : current
    }

    func executeNavigationCommand(_ command: [String: Any], locals: [String: Any], scope: String) {
        if let push = command["Push"] as? [String: Any] {
            let stackIdentity = resolveCommandStackIdentity(push["navigator"] as? String, locals: locals, scope: scope)
            let route = push["route"] as? String ?? ""
            let arguments = push["arguments"] as? [Any] ?? []
            pushNavigation(
                screenName: route,
                expressions: arguments,
                locals: locals,
                scope: scope,
                stackIdentity: stackIdentity,
                presentation: push["presentation"] as? String ?? "Card",
                detents: (push["detents"] as? [NSNumber] ?? []).map(\.doubleValue)
            )
        } else if let pop = command["Pop"] as? [String: Any] ?? (command["Pop"] != nil ? [:] : nil) {
            let stackIdentity = resolveCommandStackIdentity(pop["navigator"] as? String, locals: locals, scope: scope)
            popNavigation(
                stackIdentity: stackIdentity,
                scope: scope,
                locals: locals
            )
        } else if let popTo = command["PopTo"] as? [String: Any] {
            let stackIdentity = resolveCommandStackIdentity(popTo["navigator"] as? String, locals: locals, scope: scope)
            let entry = popTo["entry"] as? String ?? ""
            let inclusive = popTo["inclusive"] as? Bool ?? false
            popToNavigation(
                targetEntryId: entry,
                inclusive: inclusive,
                stackIdentity: stackIdentity,
                scope: scope,
                locals: locals
            )
        } else if let reset = command["Reset"] as? [String: Any] {
            let stackIdentity = resolveCommandStackIdentity(reset["navigator"] as? String, locals: locals, scope: scope)
            let route = reset["route"] as? String ?? ""
            let arguments = reset["arguments"] as? [Any] ?? []
            resetNavigation(
                screenName: route,
                expressions: arguments,
                locals: locals,
                scope: scope,
                stackIdentity: stackIdentity
            )
        } else if let replaceTop = command["ReplaceTop"] as? [String: Any] {
            let stackIdentity = resolveCommandStackIdentity(replaceTop["navigator"] as? String, locals: locals, scope: scope)
            let route = replaceTop["route"] as? String ?? ""
            let arguments = replaceTop["arguments"] as? [Any] ?? []
            popNavigation(
                stackIdentity: stackIdentity,
                scope: scope,
                locals: locals
            )
            pushNavigation(
                screenName: route,
                expressions: arguments,
                locals: locals,
                scope: scope,
                stackIdentity: stackIdentity
            )
        } else if let popCount = command["PopCount"] as? [String: Any] {
            let stackIdentity = resolveCommandStackIdentity(popCount["navigator"] as? String, locals: locals, scope: scope)
            let countValue = popCount["count"].map { evaluate($0, locals: locals, scope: scope) }
            let count = (countValue as? NSNumber)?.intValue ?? 1
            popNavigation(stackIdentity: stackIdentity, scope: scope, locals: locals, count: count)
        } else if let popToRoot = command["PopToRoot"] as? [String: Any] ?? (command["PopToRoot"] != nil ? [:] : nil) {
            let stackIdentity = resolveCommandStackIdentity(popToRoot["navigator"] as? String, locals: locals, scope: scope)
            popToRootNavigation(stackIdentity: stackIdentity, scope: scope, locals: locals)
        } else if let popToRoute = command["PopToRoute"] as? [String: Any] {
            let stackIdentity = resolveCommandStackIdentity(popToRoute["navigator"] as? String, locals: locals, scope: scope)
            let route = popToRoute["route"] as? String ?? ""
            popToRouteNavigation(route: route, stackIdentity: stackIdentity, scope: scope, locals: locals)
        } else if let selectTab = command["SelectTab"] as? [String: Any] {
            let tab = selectTab["navigator"] as? String ?? ""
            NotificationCenter.default.post(name: NSNotification.Name("NexaSelectTab"), object: tab)
        } else if let selectTabIndex = command["SelectTabIndex"] as? [String: Any] {
            let idxValue = selectTabIndex["index"].map { evaluate($0, locals: locals, scope: scope) }
            let idx = (idxValue as? NSNumber)?.intValue ?? 0
            NotificationCenter.default.post(name: NSNotification.Name("NexaSelectTab"), object: String(idx))
        } else if let openExternal = command["OpenExternalRoute"] as? [String: Any] {
            if let uriString = openExternal["uri"] as? String, let url = URL(string: uriString) {
                UIApplication.shared.open(url)
            }
        }
    }

    func perform(_ actions: [Any], scope: String, locals: [String: Any]) {
        NexaDevStateReadTracking.$isSuppressed.withValue(true) {
            _ = performActions(actions, scope: scope, locals: locals)
        }
    }

    func launchNativeTask(
        handle: String?,
        executor: String,
        actions: [Any],
        scope: String,
        locals: [String: Any],
        owner: String? = nil
    ) {
        let key: String
        let taskID = UUID().uuidString
        if let handle, !handle.isEmpty {
            key = "\(scope)/task/\(handle)"
            if let previous = foregroundTasks.removeValue(forKey: key) {
                runtimeTrace("task_cancel scope=\(runtimeTraceScope(scope))")
                previous.task.cancel()
            }
        } else {
            key = "\(scope)/task/fire-and-forget/\(UUID().uuidString)"
        }
        runtimeTrace("task_start executor=\(executor.lowercased()) scope=\(runtimeTraceScope(scope))")
        var taskLocals = locals
        taskLocals[nexaDevTaskIDLocal] = taskID
        let payload = NexaDevTaskPayload(actions: actions, scope: scope, locals: taskLocals)
        let task: Task<Void, Never>
        if executor == "Background" {
            task = Task.detached { [weak self, payload] in
                guard let self else { return }
                do {
                    _ = try await self.performAsync(
                        payload.actions,
                        scope: payload.scope,
                        locals: payload.locals
                    )
                } catch is CancellationError {
                    await self.finishNativeTask(key: key, id: taskID)
                    return
                } catch {
                    NSLog("NexaDevRuntime background task failed: %@", String(describing: error))
                    await self.reportRuntimeFailure(
                        error,
                        stackTrace: Thread.callStackSymbols.joined(separator: "\n")
                    )
                }
                await self.finishNativeTask(key: key, id: taskID)
            }
        } else {
            task = Task { @MainActor [weak self, payload] in
                guard let self else { return }
                do {
                    _ = try await self.performAsync(
                        payload.actions,
                        scope: payload.scope,
                        locals: payload.locals
                    )
                } catch is CancellationError {
                    // Let the common completion path release the registry entry.
                } catch {
                    NSLog("NexaDevRuntime foreground task failed: %@", String(describing: error))
                    self.reportRuntimeFailure(error)
                }
                self.finishNativeTask(key: key, id: taskID)
            }
        }
        foregroundTasks[key] = NexaDevForegroundTask(id: taskID, task: task, owner: owner)
    }

    func finishNativeTask(key: String, id: String) {
        guard foregroundTasks[key]?.id == id else { return }
        foregroundTasks.removeValue(forKey: key)
    }

    func cancelNativeTask(handle: String, scope: String) {
        guard !handle.isEmpty else { return }
        let key = "\(scope)/task/\(handle)"
        guard let task = foregroundTasks.removeValue(forKey: key) else { return }
        runtimeTrace("task_cancel scope=\(runtimeTraceScope(scope))")
        task.task.cancel()
    }

    func clearNativeTasks(owner: String) {
        let selected = foregroundTasks.compactMap { key, task in
            task.owner == owner ? key : nil
        }
        if !selected.isEmpty { runtimeTrace("task_cancel owner_scope count=\(selected.count)") }
        for key in selected {
            foregroundTasks.removeValue(forKey: key)?.task.cancel()
        }
    }

    func clearNativeTasks(scope: String? = nil, preserveNavigationResultWaiters: Bool = false) {
        let prefix = scope.map { "\($0)/task/" }
        let waitingTaskIDs = preserveNavigationResultWaiters ? navigationResultTaskIDs : []
        let selected: [String] = foregroundTasks.compactMap { key, task in
            guard prefix.map({ key.hasPrefix($0) }) ?? true,
                  !waitingTaskIDs.contains(task.id)
            else { return nil }
            return key
        }
        if !selected.isEmpty {
            runtimeTrace("task_cancel scope=\(scope.map { runtimeTraceScope($0) } ?? "all") count=\(selected.count)")
        }
        for key in selected {
            foregroundTasks.removeValue(forKey: key)?.task.cancel()
        }
    }

    @discardableResult
    func performActions(_ actions: [Any], scope: String, locals: [String: Any]) -> NexaDevActionFlow {
        var actionLocals = locals
        for action in actions {
            if pendingPluginFailure != nil { return .normal }
            if let unitVariant = action as? String {
                if unitVariant == NexaDevActionKind.breakAction { return .break }
                if unitVariant == NexaDevActionKind.continueAction { return .continue }
                if unitVariant == NexaDevActionKind.navigationBack {
                    popNavigation(
                        stackIdentity: actionLocals["__nexa_navigation_stack_identity"] as? String,
                        scope: scope,
                        locals: actionLocals
                    )
                }
                continue
            }
            guard let tagged = action as? [String: Any] else { continue }
            if let navigation = tagged[NexaDevActionKind.navigationPush] as? [String: Any] {
                let destination = (navigation["destination"] as? NSNumber)?.intValue
                    ?? (navigation["destination"] as? Int)
                    ?? -1
                NSLog("NexaDevRuntime performActions NavigationPush destination=%d scope=%@", destination, scope)
                pushNavigation(
                    destination: destination,
                    expressions: navigation["arguments"] as? [Any] ?? [],
                    locals: actionLocals,
                    scope: scope,
                    presentation: navigation["presentation"] as? String ?? "Card",
                    detents: (navigation["detents"] as? [NSNumber] ?? []).map(\.doubleValue),
                    transition: navigation["transition"] as? String,
                    animation: navigation["animation"]
                )
                continue
            }
            if let command = tagged[NexaDevActionKind.navigationCommand] as? [String: Any] {
                executeNavigationCommand(command, locals: actionLocals, scope: scope)
                continue
            }
            if tagged[NexaDevActionKind.navigationBack] != nil {
                popNavigation(
                    stackIdentity: actionLocals["__nexa_navigation_stack_identity"] as? String,
                    scope: scope,
                    locals: actionLocals
                )
                continue
            }
            if let backResult = tagged[NexaDevActionKind.navigationBackWithResult] as? [String: Any] {
                let value = backResult["value"].map { evaluate($0, locals: actionLocals, scope: scope) } ?? NSNull()
                popNavigation(
                    stackIdentity: actionLocals["__nexa_navigation_stack_identity"] as? String,
                    scope: scope,
                    locals: actionLocals,
                    result: value
                )
                continue
            }
            if let binding = tagged[NexaDevActionKind.letBinding] as? [String: Any],
               let name = binding["name"] as? String,
               let expression = binding["value"] {
                actionLocals[name] = evaluate(expression, locals: actionLocals, scope: scope)
                continue
            }
            if let assignment = tagged[NexaDevActionKind.assign] as? [String: Any],
               let name = assignment["name"] as? String,
               let expression = assignment["value"] {
                let value = evaluate(expression, locals: actionLocals, scope: scope)
                setValue(name, value: value, scope: scope)
                actionLocals[name] = value
            } else if let expression = tagged[NexaDevActionKind.expression] {
                _ = evaluate(expression, locals: actionLocals, scope: scope)
            } else if let branch = tagged[NexaDevActionKind.ifAction] as? [String: Any],
                      let condition = branch["condition"] {
                let selected = truthy(evaluate(condition, locals: actionLocals, scope: scope))
                    ? branch["then_branch"] as? [Any]
                    : branch["else_branch"] as? [Any]
                let flow = performActions(selected ?? [], scope: scope, locals: actionLocals)
                if flow != .normal { return flow }
            } else if let loop = tagged[NexaDevActionKind.forLoop] as? [String: Any],
                      let name = loop["name"] as? String,
                      let iterableExpression = loop["iterable"] {
                let values = evaluate(iterableExpression, locals: actionLocals, scope: scope)
                let items: [Any]
                if let array = values as? [Any] { items = array }
                else if let set = NexaDevValueCodec.asSet(values) {
                    items = set.sorted { $0.stableOrderKey < $1.stableOrderKey }.map(\.value)
                }
                else if let range = values as? Range<Int> { items = Array(range) }
                else if let range = values as? ClosedRange<Int> { items = Array(range) }
                else { items = [] }
                iterationLoop: for item in items {
                    var iterationLocals = actionLocals
                    iterationLocals[name] = item
                    switch performActions(loop["body"] as? [Any] ?? [], scope: scope, locals: iterationLocals) {
                    case .break: break iterationLoop
                    case .normal, .continue: continue
                    }
                }
            } else if let loop = tagged[NexaDevActionKind.forMap] as? [String: Any],
                      let keyName = loop["key_name"] as? String,
                      let valueName = loop["value_name"] as? String,
                      let iterableExpression = loop["iterable"],
                      let map = evaluate(iterableExpression, locals: actionLocals, scope: scope) as? [String: Any] {
                iterationLoop: for key in map.keys.sorted() {
                    var iterationLocals = actionLocals
                    iterationLocals[keyName] = key
                    iterationLocals[valueName] = map[key] ?? NSNull()
                    switch performActions(loop["body"] as? [Any] ?? [], scope: scope, locals: iterationLocals) {
                    case .break: break iterationLoop
                    case .normal, .continue: continue
                    }
                }
            } else if let loop = tagged[NexaDevActionKind.whileLoop] as? [String: Any], let condition = loop["condition"] {
                iterationLoop: for _ in 0..<10_000 {
                    guard truthy(evaluate(condition, locals: actionLocals, scope: scope)) else { break }
                    switch performActions(loop["body"] as? [Any] ?? [], scope: scope, locals: actionLocals) {
                    case .break: break iterationLoop
                    case .normal, .continue: continue
                    }
                }
            } else if let assignment = tagged[NexaDevActionKind.nativePropertyAssign] as? [String: Any],
                      let receiverExpression = assignment["receiver"],
                      let property = assignment["property"] as? String,
                      let valueExpression = assignment["value"] {
                let receiver = evaluate(receiverExpression, locals: actionLocals, scope: scope)
                let value = evaluate(valueExpression, locals: actionLocals, scope: scope)
                if !NexaDevPluginBridge.writeInstanceProperty(receiver: receiver, property: property, value: value) {
                    NSLog("NexaDevRuntime: native property write is unsupported: %@", property)
                }
            } else if let subscription = tagged[NexaDevActionKind.nativeEventSubscribe] as? [String: Any],
                      let receiverExpression = subscription["receiver"],
                      let property = subscription["property"] as? String {
                let receiver = evaluate(receiverExpression, locals: actionLocals, scope: scope)
                if !subscribeNativeEvent(
                    receiver: receiver,
                    property: property,
                    subscription["actions"] as? [Any] ?? [],
                    parameters: subscription["parameters"] as? [String] ?? [],
                    scope: scope,
                    locals: actionLocals
                ) {
                    NSLog("NexaDevRuntime: native event subscription is unsupported: %@", property)
                }
            } else if let subscription = tagged[NexaDevActionKind.networkStatusSubscribe] as? [String: Any],
                      let parameter = subscription["parameter"] as? String {
                subscribeNetworkStatus(
                    parameter: parameter,
                    actions: subscription["actions"] as? [Any] ?? [],
                    scope: scope,
                    locals: actionLocals
                )
            } else if let task = tagged[NexaDevActionKind.taskLaunch] as? [String: Any] {
                launchNativeTask(
                    handle: task["handle"] as? String,
                    executor: task["executor"] as? String ?? "Main",
                    actions: task["actions"] as? [Any] ?? [],
                    scope: scope,
                    locals: actionLocals,
                    owner: actionLocals[nexaDevTaskOwnerLocal] as? String
                )
            } else if let task = tagged[NexaDevActionKind.taskCancel] as? [String: Any],
                      let handle = task["handle"] as? String {
                cancelNativeTask(handle: handle, scope: scope)
            } else if let animated = tagged[NexaDevActionKind.withAnimation] as? [String: Any] {
                let actions = animated["actions"] as? [Any] ?? []
                let targets = animated["animated_states"] as? [String] ?? []
                let flow: NexaDevActionFlow
                if targets.isEmpty {
                    flow = performActions(actions, scope: scope, locals: actionLocals)
                } else {
                    flow = withAnimation(nexaDevAnimation(animated["animation"])) {
                        performActions(actions, scope: scope, locals: actionLocals)
                    }
                }
                if flow != .normal { return flow }
            } else if let mutation = tagged[NexaDevActionKind.collectionMutation] as? [String: Any],
                      let name = mutation["name"] as? String {
                performCollectionMutation(mutation, name: name, scope: scope, locals: actionLocals)
            } else if let tryCatch = tagged[NexaDevActionKind.tryCatch] as? [String: Any] {
                pendingPluginFailure = nil
                let flow = performActions(tryCatch["body"] as? [Any] ?? [], scope: scope, locals: actionLocals)
                if flow != .normal { return flow }
                if let failure = pendingPluginFailure {
                    pendingPluginFailure = nil
                    if let caught = performPluginFailureCatch(
                        failure,
                        arms: tryCatch["error_catches"] as? [Any] ?? [],
                        scope: scope,
                        locals: actionLocals
                    ) {
                        if caught != .normal { return caught }
                    } else if let catchBody = tryCatch["catch_body"] as? [Any] {
                        let catchFlow = performActions(catchBody, scope: scope, locals: actionLocals)
                        if catchFlow != .normal { return catchFlow }
                    } else {
                        pendingPluginFailure = failure
                    }
                }
            } else if tagged[NexaDevActionKind.breakAction] != nil {
                return .break
            } else if tagged[NexaDevActionKind.continueAction] != nil {
                return .continue
            }
        }
        return .normal
    }

    func performCollectionMutation(
        _ mutation: [String: Any],
        name: String,
        scope: String,
        locals: [String: Any]
    ) {
        let arguments = (mutation["arguments"] as? [Any] ?? []).map { evaluate($0, locals: locals, scope: scope) }
        applyCollectionMutation(mutation, name: name, scope: scope, arguments: arguments)
    }

    func devNativeEventHandler(
        _ actions: [Any],
        parameters: [String],
        scope: String,
        locals: [String: Any]
    ) -> ([Any]) -> Void {
        { [weak self] arguments in
            Task { @MainActor [weak self] in
                guard let self else { return }
                var eventLocals = locals
                for (name, value) in zip(parameters, arguments) { eventLocals[name] = value }
                do {
                    _ = try await self.performAsync(actions, scope: scope, locals: eventLocals)
                } catch {
                    NSLog("NexaDevRuntime native event action failed: %@", String(describing: error))
                    self.reportRuntimeFailure(error)
                }
            }
        }
    }

    func devReturningNativeEventHandler(
        _ actions: [Any],
        parameters: [String],
        scope: String,
        locals: [String: Any]
    ) -> (@Sendable ([Any]) async throws -> Any?) {
        let payload = NexaDevTaskPayload(actions: actions, scope: scope, locals: locals)
        return { [weak self, payload, parameters] arguments in
            guard let self else { return nil }
            var eventLocals = payload.locals
            for (name, value) in zip(parameters, arguments) { eventLocals[name] = value }
            let eventPayload = NexaDevTaskPayload(
                actions: payload.actions,
                scope: payload.scope,
                locals: eventLocals
            )
            let task = Task { @MainActor [weak self, eventPayload] () -> NexaDevDynamicValue in
                guard let self else { return NexaDevDynamicValue(value: nil) }
                do {
                    let flow = try await self.performFunctionAsync(
                        eventPayload.actions,
                        scope: eventPayload.scope,
                        locals: eventPayload.locals
                    )
                    if case .returned(let value) = flow {
                        return NexaDevDynamicValue(value: value)
                    }
                } catch {
                    NSLog("NexaDevRuntime native returning event action failed: %@", String(describing: error))
                    self.reportRuntimeFailure(error)
                }
                return NexaDevDynamicValue(value: nil)
            }
            return await task.value.value
        }
    }

    @discardableResult
    func subscribeNativeEvent(
        receiver: Any,
        property: String,
        _ actions: [Any],
        parameters: [String],
        scope: String,
        locals: [String: Any]
    ) -> Bool {
        let nativeReceiver = receiver as AnyObject
        let returningCallback = devReturningNativeEventHandler(actions, parameters: parameters, scope: scope, locals: locals)
        if NexaDevPluginBridge.subscribeReturningInstanceEvent(
            receiver: receiver,
            property: property,
            handler: returningCallback
        ) {
            nativeEventSubscriptions.removeAll { $0.receiver === nativeReceiver && $0.property == property }
            nativeEventSubscriptions.append(NexaDevNativeEventSubscription(
                receiver: nativeReceiver,
                property: property,
                actions: actions,
                parameters: parameters,
                scope: scope,
                locals: locals
            ))
            return true
        }

        let callback = devNativeEventHandler(actions, parameters: parameters, scope: scope, locals: locals)
        guard NexaDevPluginBridge.subscribeInstanceEvent(
            receiver: receiver,
            property: property,
            handler: callback
        ) else { return false }
        nativeEventSubscriptions.removeAll { $0.receiver === nativeReceiver && $0.property == property }
        nativeEventSubscriptions.append(NexaDevNativeEventSubscription(
            receiver: nativeReceiver,
            property: property,
            actions: actions,
            parameters: parameters,
            scope: scope,
            locals: locals
        ))
        return true
    }

    func subscribeNetworkStatus(
        parameter: String,
        actions: [Any],
        scope: String,
        locals: [String: Any]
    ) {
        let id = "\(scope)/\(parameter)"
        let callback = devNativeEventHandler(actions, parameters: [parameter], scope: scope, locals: locals)
        NexaDevNetworkPathStatus.shared.setStatusHandler(id: id) { online in
            callback([online])
        }
        networkStatusSubscriptions.removeAll { $0.id == id }
        networkStatusSubscriptions.append(NexaDevNetworkStatusSubscription(
            id: id,
            parameter: parameter,
            actions: actions,
            scope: scope,
            locals: locals
        ))
    }

    func refreshNativeEventSubscriptions(module: [String: Any]) {
        let previousNetworkSubscriptions = networkStatusSubscriptions
        networkStatusSubscriptions.removeAll(keepingCapacity: true)
        for subscription in previousNetworkSubscriptions {
            NexaDevNetworkPathStatus.shared.setStatusHandler(id: subscription.id, handler: nil)
            if let replacement = networkStatusAction(
                in: module,
                scope: subscription.scope,
                parameter: subscription.parameter
            ) {
                subscribeNetworkStatus(
                    parameter: subscription.parameter,
                    actions: replacement["actions"] as? [Any] ?? [],
                    scope: subscription.scope,
                    locals: subscription.locals
                )
            }
        }
        let previous = nativeEventSubscriptions
        nativeEventSubscriptions.removeAll(keepingCapacity: true)
        for subscription in previous {
            _ = NexaDevPluginBridge.clearInstanceEvent(
                receiver: subscription.receiver,
                property: subscription.property
            )
        }
        var candidates: [[String: Any]] = []
        collectNativeEventSubscriptions(module, into: &candidates)
        for subscription in previous {
            var replacement: [String: Any]?
            for candidate in candidates where candidate["property"] as? String == subscription.property {
                guard let receiverExpression = candidate["receiver"],
                      let resolved = stableNativeEventReceiver(
                        receiverExpression,
                        locals: subscription.locals,
                        scope: subscription.scope
                      ) as? AnyObject,
                      resolved === subscription.receiver
                else { continue }
                replacement = candidate
            }
            guard let replacement else { continue }
            _ = subscribeNativeEvent(
                receiver: subscription.receiver,
                property: subscription.property,
                replacement["actions"] as? [Any] ?? [],
                parameters: replacement["parameters"] as? [String] ?? [],
                scope: subscription.scope,
                locals: subscription.locals
            )
        }

        if let actions = module["on_appear"] as? [Any] {
            installLifecycleNativeEventSubscriptions(actions, scope: "app", locals: [:])
        }
        let screens = module["screens"] as? [[String: Any]] ?? []
        for (scope, parameters) in activeScreenParameters {
            guard let screenName = scope.split(separator: "/").last.map(String.init),
                  let screen = screens.first(where: { $0["name"] as? String == screenName }),
                  let actions = screen["on_appear"] as? [Any]
            else { continue }
            installLifecycleNativeEventSubscriptions(actions, scope: scope, locals: parameters)
        }
    }

    private func installLifecycleNativeEventSubscriptions(
        _ actions: [Any],
        scope: String,
        locals: [String: Any]
    ) {
        for raw in actions {
            guard let tagged = raw as? [String: Any], let (kind, payload) = tagged.first else { continue }
            let fields = payload as? [String: Any] ?? [:]
            if kind == NexaDevActionKind.nativeEventSubscribe,
               let receiverExpression = fields["receiver"],
               let property = fields["property"] as? String,
               let receiver = stableNativeEventReceiver(receiverExpression, locals: locals, scope: scope) {
                let alreadyInstalled = nativeEventSubscriptions.contains {
                    $0.receiver === (receiver as AnyObject) && $0.property == property
                }
                if !alreadyInstalled {
                    _ = subscribeNativeEvent(
                        receiver: receiver,
                        property: property,
                        fields["actions"] as? [Any] ?? [],
                        parameters: fields["parameters"] as? [String] ?? [],
                        scope: scope,
                        locals: locals
                    )
                }
                continue
            }
            if kind == NexaDevActionKind.networkStatusSubscribe,
               let parameter = fields["parameter"] as? String {
                let id = "\(scope)/\(parameter)"
                if !networkStatusSubscriptions.contains(where: { $0.id == id }) {
                    subscribeNetworkStatus(
                        parameter: parameter,
                        actions: fields["actions"] as? [Any] ?? [],
                        scope: scope,
                        locals: locals
                    )
                }
                continue
            }
            if kind == NexaDevActionKind.ifAction, let condition = fields["condition"] {
                let selected = truthy(evaluate(condition, locals: locals, scope: scope))
                    ? fields["then_branch"] as? [Any]
                    : fields["else_branch"] as? [Any]
                if let selected {
                    installLifecycleNativeEventSubscriptions(selected, scope: scope, locals: locals)
                }
            } else if kind == NexaDevActionKind.forLoop,
                      let name = fields["name"] as? String,
                      let iterable = fields["iterable"] {
                let values = evaluate(iterable, locals: locals, scope: scope)
                let items = (values as? [Any]) ?? (values as? Set<NexaDevHashableValue>)?.map(\.value) ?? []
                for item in items {
                    var iterationLocals = locals
                    iterationLocals[name] = item
                    installLifecycleNativeEventSubscriptions(
                        fields["body"] as? [Any] ?? [], scope: scope, locals: iterationLocals
                    )
                }
            } else if kind == NexaDevActionKind.forMap,
                      let keyName = fields["key_name"] as? String,
                      let valueName = fields["value_name"] as? String,
                      let iterable = fields["iterable"] {
                let values = evaluate(iterable, locals: locals, scope: scope) as? [String: Any] ?? [:]
                for key in values.keys.sorted() {
                    var iterationLocals = locals
                    iterationLocals[keyName] = key
                    iterationLocals[valueName] = values[key] ?? NSNull()
                    installLifecycleNativeEventSubscriptions(
                        fields["body"] as? [Any] ?? [], scope: scope, locals: iterationLocals
                    )
                }
            } else if kind == NexaDevActionKind.whileLoop, let condition = fields["condition"] {
                for _ in 0..<10_000 {
                    guard truthy(evaluate(condition, locals: locals, scope: scope)) else { break }
                    installLifecycleNativeEventSubscriptions(
                        fields["body"] as? [Any] ?? [], scope: scope, locals: locals
                    )
                }
            }
        }
    }

    func clearNativeEventSubscriptions(scope: String? = nil) {
        let removedNetwork = networkStatusSubscriptions.filter { scope == nil || $0.scope == scope }
        networkStatusSubscriptions.removeAll { scope == nil || $0.scope == scope }
        for subscription in removedNetwork {
            NexaDevNetworkPathStatus.shared.setStatusHandler(id: subscription.id, handler: nil)
        }
        let removed = nativeEventSubscriptions.filter { scope == nil || $0.scope == scope }
        nativeEventSubscriptions.removeAll { scope == nil || $0.scope == scope }
        for subscription in removed {
            _ = NexaDevPluginBridge.clearInstanceEvent(
                receiver: subscription.receiver,
                property: subscription.property
            )
        }
    }

    private func stableNativeEventReceiver(
        _ expression: Any,
        locals: [String: Any],
        scope: String
    ) -> Any? {
        guard let tagged = expression as? [String: Any],
              let (kind, payload) = tagged.first
        else { return nil }
        switch kind {
        case NexaDevExprKind.state:
            return evaluate(expression, locals: locals, scope: scope)
        case NexaDevExprKind.member:
            guard let member = payload as? [String: Any],
                  let base = member["base"],
                  stableNativeEventReceiver(base, locals: locals, scope: scope) != nil
            else { return nil }
            return evaluate(expression, locals: locals, scope: scope)
        default:
            return nil
        }
    }

    private func collectNativeEventSubscriptions(_ value: Any, into result: inout [[String: Any]]) {
        if let array = value as? [Any] {
            for item in array { collectNativeEventSubscriptions(item, into: &result) }
        } else if let object = value as? [String: Any] {
            if let subscription = object[NexaDevActionKind.nativeEventSubscribe] as? [String: Any] {
                result.append(subscription)
            }
            for nested in object.values { collectNativeEventSubscriptions(nested, into: &result) }
        }
    }

    private func networkStatusAction(
        in module: [String: Any],
        scope: String,
        parameter: String
    ) -> [String: Any]? {
        let roots: [Any]
        if scope == "app" {
            roots = ["body", "on_appear", "on_active", "on_inactive", "on_background"]
                .compactMap { module[$0] }
        } else if scope.hasPrefix("screen/"),
                  let screenName = scope.split(separator: "/").last.map(String.init),
                  let screen = (module["screens"] as? [[String: Any]] ?? [])
                    .first(where: { $0["name"] as? String == screenName }) {
            roots = ["body", "on_appear", "on_disappear"].compactMap { screen[$0] }
        } else if scope.hasPrefix("component/"),
                  let componentName = scope.split(separator: "/").last.map(String.init),
                  let component = (module["components"] as? [[String: Any]] ?? [])
                    .first(where: { $0["name"] as? String == componentName }) {
            roots = [component["body"]].compactMap { $0 }
        } else {
            roots = [module]
        }
        for root in roots {
            if let action = findNetworkStatusAction(in: root, parameter: parameter) {
                return action
            }
        }
        return nil
    }

    private func findNetworkStatusAction(in value: Any, parameter: String) -> [String: Any]? {
        if let array = value as? [Any] {
            for item in array {
                if let match = findNetworkStatusAction(in: item, parameter: parameter) { return match }
            }
        } else if let object = value as? [String: Any] {
            if let subscription = object[NexaDevActionKind.networkStatusSubscribe] as? [String: Any],
               subscription["parameter"] as? String == parameter {
                return subscription
            }
            for nested in object.values {
                if let match = findNetworkStatusAction(in: nested, parameter: parameter) { return match }
            }
        }
        return nil
    }

    private func applyCollectionMutation(
        _ mutation: [String: Any],
        name: String,
        scope: String,
        arguments: [Any]
    ) {
        switch mutation["operation"] as? String {
        case NexaDevCollectionMutationKind.arrayAppend:
            var array = value(name, scope: scope) as? [Any] ?? []
            if let item = arguments.first { array.append(item) }
            setValue(name, value: array, scope: scope)
        case NexaDevCollectionMutationKind.arrayRemoveAt:
            var array = value(name, scope: scope) as? [Any] ?? []
            if let index = (arguments.first as? NSNumber)?.intValue, array.indices.contains(index) { array.remove(at: index) }
            setValue(name, value: array, scope: scope)
        case NexaDevCollectionMutationKind.arrayMove:
            var array = value(name, scope: scope) as? [Any] ?? []
            if arguments.count >= 2,
               let from = (arguments[0] as? NSNumber)?.intValue,
               let to = (arguments[1] as? NSNumber)?.intValue,
               array.indices.contains(from), array.indices.contains(to), from != to {
                let item = array.remove(at: from)
                array.insert(item, at: to)
            }
            setValue(name, value: array, scope: scope)
        case NexaDevCollectionMutationKind.arrayMoveSubset:
            var array = value(name, scope: scope) as? [Any] ?? []
            guard arguments.count >= 3,
                  let from = (arguments[0] as? NSNumber)?.intValue,
                  let to = (arguments[1] as? NSNumber)?.intValue,
                  let subset = arguments[2] as? [Any],
                  subset.indices.contains(from), subset.indices.contains(to), from != to else { return }
            var reordered = subset
            let moved = reordered.remove(at: from)
            reordered.insert(moved, at: to)
            var cursor = 0
            for index in array.indices where cursor < subset.count {
                if NexaDevHashableValue(array[index]) == NexaDevHashableValue(subset[cursor]) {
                    array[index] = reordered[cursor]
                    cursor += 1
                }
            }
            if cursor == subset.count { setValue(name, value: array, scope: scope) }
        case NexaDevCollectionMutationKind.setInsert, NexaDevCollectionMutationKind.setRemove:
            var set = NexaDevValueCodec.asSet(value(name, scope: scope)) ?? []
            if let item = arguments.first.map(NexaDevHashableValue.init) {
                if mutation["operation"] as? String == NexaDevCollectionMutationKind.setInsert { set.insert(item) } else { set.remove(item) }
            }
            setValue(name, value: set, scope: scope)
        case NexaDevCollectionMutationKind.replace:
            // A collection state keeps its identity: only the contents are
            // replaced, which is what the generated code does too.
            if let replacement = arguments.first { setValue(name, value: replacement, scope: scope) }
        case NexaDevCollectionMutationKind.mapSet, NexaDevCollectionMutationKind.mapRemove:
            var map = value(name, scope: scope) as? [String: Any] ?? [:]
            if let key = arguments.first.map(stringify) {
                if mutation["operation"] as? String == NexaDevCollectionMutationKind.mapSet, arguments.count > 1 { map[key] = arguments[1] }
                else { map.removeValue(forKey: key) }
            }
            setValue(name, value: map, scope: scope)
        case NexaDevCollectionMutationKind.mapClear:
            setValue(name, value: [String: Any](), scope: scope)
        default: break
        }
    }

    func performAsync(
        _ actions: [Any],
        scope: String,
        locals: [String: Any]
    ) async throws -> NexaDevActionFlow {
        try await NexaDevStateReadTracking.$isSuppressed.withValue(true) {
            try await performAsyncTracked(actions, scope: scope, locals: locals)
        }
    }

    private func performAsyncTracked(
        _ actions: [Any],
        scope: String,
        locals: [String: Any]
    ) async throws -> NexaDevActionFlow {
        var actionLocals = locals
        for action in actions {
            try Task.checkCancellation()
            if let flow = action as? String {
                if flow == NexaDevActionKind.breakAction { return .break }
                if flow == NexaDevActionKind.continueAction { return .continue }
                if flow == NexaDevActionKind.navigationBack {
                    popNavigation(
                        stackIdentity: actionLocals["__nexa_navigation_stack_identity"] as? String,
                        scope: scope,
                        locals: actionLocals
                    )
                }
                continue
            }
            guard let tagged = action as? [String: Any] else { continue }
            if let binding = tagged[NexaDevActionKind.letBinding] as? [String: Any],
               let name = binding["name"] as? String,
               let expression = binding["value"] {
                actionLocals[name] = try await evaluateAsync(expression, locals: actionLocals, scope: scope)
            } else if let navigation = tagged[NexaDevActionKind.navigationPush] as? [String: Any] {
                let destination = (navigation["destination"] as? NSNumber)?.intValue
                    ?? (navigation["destination"] as? Int)
                    ?? -1
                pushNavigation(
                    destination: destination,
                    expressions: navigation["arguments"] as? [Any] ?? [],
                    locals: actionLocals,
                    scope: scope,
                    presentation: navigation["presentation"] as? String ?? "Card",
                    detents: (navigation["detents"] as? [NSNumber] ?? []).map(\.doubleValue)
                )
            } else if tagged[NexaDevActionKind.navigationBack] != nil {
                popNavigation(
                    stackIdentity: actionLocals["__nexa_navigation_stack_identity"] as? String,
                    scope: scope,
                    locals: actionLocals
                )
            } else if let backResult = tagged[NexaDevActionKind.navigationBackWithResult] as? [String: Any] {
                let value = backResult["value"].map { evaluate($0, locals: actionLocals, scope: scope) } ?? NSNull()
                popNavigation(
                    stackIdentity: actionLocals["__nexa_navigation_stack_identity"] as? String,
                    scope: scope,
                    locals: actionLocals,
                    result: value
                )
            } else if let command = tagged[NexaDevActionKind.navigationCommand] as? [String: Any] {
                executeNavigationCommand(command, locals: actionLocals, scope: scope)
            } else if let tryCatch = tagged[NexaDevActionKind.tryCatch] as? [String: Any] {
                do {
                    let flow = try await performAsync(
                        tryCatch["body"] as? [Any] ?? [],
                        scope: scope,
                        locals: actionLocals
                    )
                    if flow != .normal { return flow }
                } catch is CancellationError {
                    throw CancellationError()
                } catch {
                    if let failure = error as? NexaDevPluginFailure,
                       let flow = try await performPluginFailureCatchAsync(
                           failure,
                           arms: tryCatch["error_catches"] as? [Any] ?? [],
                           scope: scope,
                           locals: actionLocals
                       ) {
                        if flow != .normal { return flow }
                    } else if let catchBody = tryCatch["catch_body"] as? [Any] {
                        let flow = try await performAsync(catchBody, scope: scope, locals: actionLocals)
                        if flow != .normal { return flow }
                    } else {
                        NSLog("NexaDevRuntime async dev action failed: %@", String(describing: error))
                        throw error
                    }
                }
            } else if let assignment = tagged[NexaDevActionKind.assign] as? [String: Any],
               let name = assignment["name"] as? String,
               let expression = assignment["value"] {
                let value = try await evaluateAsync(expression, locals: actionLocals, scope: scope)
                setValue(name, value: value, scope: scope)
            } else if let assignment = tagged[NexaDevActionKind.nativePropertyAssign] as? [String: Any],
                      let receiverExpression = assignment["receiver"],
                      let property = assignment["property"] as? String,
                      let valueExpression = assignment["value"] {
                let receiver = try await evaluateAsync(receiverExpression, locals: actionLocals, scope: scope)
                let value = try await evaluateAsync(valueExpression, locals: actionLocals, scope: scope)
                if !NexaDevPluginBridge.writeInstanceProperty(receiver: receiver, property: property, value: value) {
                    NSLog("NexaDevRuntime: native property write is unsupported: %@", property)
                }
            } else if let subscription = tagged[NexaDevActionKind.nativeEventSubscribe] as? [String: Any],
                      let receiverExpression = subscription["receiver"],
                      let property = subscription["property"] as? String {
                let receiver = try await evaluateAsync(receiverExpression, locals: actionLocals, scope: scope)
                if !subscribeNativeEvent(
                    receiver: receiver,
                    property: property,
                    subscription["actions"] as? [Any] ?? [],
                    parameters: subscription["parameters"] as? [String] ?? [],
                    scope: scope,
                    locals: actionLocals
                ) {
                    NSLog("NexaDevRuntime: native event subscription is unsupported: %@", property)
                }
            } else if let subscription = tagged[NexaDevActionKind.networkStatusSubscribe] as? [String: Any],
                      let parameter = subscription["parameter"] as? String {
                subscribeNetworkStatus(
                    parameter: parameter,
                    actions: subscription["actions"] as? [Any] ?? [],
                    scope: scope,
                    locals: actionLocals
                )
            } else if let task = tagged[NexaDevActionKind.taskLaunch] as? [String: Any] {
                launchNativeTask(
                    handle: task["handle"] as? String,
                    executor: task["executor"] as? String ?? "Main",
                    actions: task["actions"] as? [Any] ?? [],
                    scope: scope,
                    locals: actionLocals,
                    owner: actionLocals[nexaDevTaskOwnerLocal] as? String
                )
            } else if let task = tagged[NexaDevActionKind.taskCancel] as? [String: Any],
                      let handle = task["handle"] as? String {
                cancelNativeTask(handle: handle, scope: scope)
            } else if let animated = tagged[NexaDevActionKind.withAnimation] as? [String: Any] {
                let actions = animated["actions"] as? [Any] ?? []
                let targets = animated["animated_states"] as? [String] ?? []
                let flow: NexaDevActionFlow
                if targets.isEmpty {
                    flow = performActions(actions, scope: scope, locals: actionLocals)
                } else {
                    flow = withAnimation(nexaDevAnimation(animated["animation"])) {
                        performActions(actions, scope: scope, locals: actionLocals)
                    }
                }
                if flow != .normal { return flow }
            } else if let branch = tagged[NexaDevActionKind.ifAction] as? [String: Any],
                      let condition = branch["condition"] {
                let value = try await evaluateAsync(condition, locals: actionLocals, scope: scope)
                let selected = truthy(value)
                    ? branch["then_branch"] as? [Any]
                    : branch["else_branch"] as? [Any]
                let flow = try await performAsync(selected ?? [], scope: scope, locals: actionLocals)
                if flow != .normal { return flow }
            } else if let expression = tagged[NexaDevActionKind.expression] {
                _ = try await evaluateAsync(expression, locals: actionLocals, scope: scope)
            } else if let loop = tagged[NexaDevActionKind.forLoop] as? [String: Any],
                      let name = loop["name"] as? String,
                      let iterableExpression = loop["iterable"] {
                let evaluated = try await evaluateAsync(iterableExpression, locals: actionLocals, scope: scope)
                let items: [Any]
                if let array = evaluated as? [Any] {
                    items = array
                } else if let set = NexaDevValueCodec.asSet(evaluated) {
                    items = set.sorted { $0.stableOrderKey < $1.stableOrderKey }.map(\.value)
                } else {
                    items = []
                }
                iterationLoop: for item in items {
                    var iterationLocals = actionLocals
                    iterationLocals[name] = item
                    switch try await performAsync(
                        loop["body"] as? [Any] ?? [],
                        scope: scope,
                        locals: iterationLocals
                    ) {
                    case .break: break iterationLoop
                    case .continue, .normal: continue
                    }
                }
            } else if let loop = tagged[NexaDevActionKind.forMap] as? [String: Any],
                      let keyName = loop["key_name"] as? String,
                      let valueName = loop["value_name"] as? String,
                      let iterableExpression = loop["iterable"],
                      let map = try await evaluateAsync(iterableExpression, locals: actionLocals, scope: scope) as? [String: Any] {
                iterationLoop: for key in map.keys.sorted() {
                    var iterationLocals = actionLocals
                    iterationLocals[keyName] = key
                    iterationLocals[valueName] = map[key] ?? NSNull()
                    switch try await performAsync(
                        loop["body"] as? [Any] ?? [],
                        scope: scope,
                        locals: iterationLocals
                    ) {
                    case .break: break iterationLoop
                    case .continue, .normal: continue
                    }
                }
            } else if let loop = tagged[NexaDevActionKind.whileLoop] as? [String: Any], let condition = loop["condition"] {
                var iterationsUntilYield = 0
                iterationLoop: while true {
                    try Task.checkCancellation()
                    guard truthy(try await evaluateAsync(condition, locals: actionLocals, scope: scope)) else { break }
                    switch try await performAsync(
                        loop["body"] as? [Any] ?? [],
                        scope: scope,
                        locals: actionLocals
                    ) {
                    case .break: break iterationLoop
                    case .continue, .normal: break
                    }
                    iterationsUntilYield += 1
                    if iterationsUntilYield == nexaDevAsyncWhileYieldInterval {
                        iterationsUntilYield = 0
                        await Task.yield()
                    }
                }
            } else if let mutation = tagged[NexaDevActionKind.collectionMutation] as? [String: Any],
                      let name = mutation["name"] as? String {
                var arguments: [Any] = []
                for argument in mutation["arguments"] as? [Any] ?? [] {
                    arguments.append(try await evaluateAsync(argument, locals: actionLocals, scope: scope))
                }
                applyCollectionMutation(mutation, name: name, scope: scope, arguments: arguments)
            } else if tagged[NexaDevActionKind.breakAction] != nil {
                return .break
            } else if tagged[NexaDevActionKind.continueAction] != nil {
                return .continue
            }
        }
        return .normal
    }

    func performFunctionActions(
        _ actions: [Any],
        scope: String,
        locals: [String: Any]
    ) -> NexaDevFunctionFlow {
        var functionLocals = locals
        for action in actions {
            guard let tagged = action as? [String: Any] else { continue }
            if let binding = tagged[NexaDevActionKind.letBinding] as? [String: Any],
               let name = binding["name"] as? String,
               let value = binding["value"] {
                functionLocals[name] = evaluate(value, locals: functionLocals, scope: scope)
            } else if let returned = tagged[NexaDevActionKind.returnAction] as? [String: Any],
                      let value = returned["value"] {
                return .returned(evaluate(value, locals: functionLocals, scope: scope))
            } else if let expression = tagged[NexaDevActionKind.expression] {
                _ = evaluate(expression, locals: functionLocals, scope: scope)
            } else if let branch = tagged[NexaDevActionKind.ifAction] as? [String: Any],
                      let condition = branch["condition"] {
                let selected = truthy(evaluate(condition, locals: functionLocals, scope: scope))
                    ? branch["then_branch"] as? [Any]
                    : branch["else_branch"] as? [Any]
                let flow = performFunctionActions(selected ?? [], scope: scope, locals: functionLocals)
                switch flow {
                case .normal: break
                case .returned, .break, .continue: return flow
                }
            } else if let tryCatch = tagged[NexaDevActionKind.tryCatch] as? [String: Any] {
                pendingPluginFailure = nil
                let flow = performFunctionActions(
                    tryCatch["body"] as? [Any] ?? [],
                    scope: scope,
                    locals: functionLocals
                )
                let failure = pendingPluginFailure
                pendingPluginFailure = nil
                if let failure {
                    if let caught = performFunctionPluginFailureCatch(
                        failure,
                        arms: tryCatch["error_catches"] as? [Any] ?? [],
                        scope: scope,
                        locals: functionLocals
                    ) {
                        switch caught {
                        case .normal: break
                        case .returned, .break, .continue: return caught
                        }
                    } else if let catchBody = tryCatch["catch_body"] as? [Any] {
                        let catchFlow = performFunctionActions(catchBody, scope: scope, locals: functionLocals)
                        switch catchFlow {
                        case .normal: break
                        case .returned, .break, .continue: return catchFlow
                        }
                    } else {
                        pendingPluginFailure = failure
                    }
                } else {
                    switch flow {
                    case .normal: break
                    case .returned, .break, .continue: return flow
                    }
                }
            } else if let loop = tagged[NexaDevActionKind.forLoop] as? [String: Any],
                      let name = loop["name"] as? String,
                      let iterable = loop["iterable"] {
                let evaluated = evaluate(iterable, locals: functionLocals, scope: scope)
                let items: [Any]
                if let array = evaluated as? [Any] { items = array }
                else if let set = NexaDevValueCodec.asSet(evaluated) {
                    items = set.sorted { $0.stableOrderKey < $1.stableOrderKey }.map(\.value)
                } else { items = [] }
                iteration: for item in items {
                    var iterationLocals = functionLocals
                    iterationLocals[name] = item
                    switch performFunctionActions(loop["body"] as? [Any] ?? [], scope: scope, locals: iterationLocals) {
                    case .normal, .continue: continue
                    case .break: break iteration
                    case .returned(let value): return .returned(value)
                    }
                }
            } else if tagged[NexaDevActionKind.breakAction] != nil {
                return .break
            } else if tagged[NexaDevActionKind.continueAction] != nil {
                return .continue
            }
            if pendingPluginFailure != nil { return .normal }
        }
        return .normal
    }

    private func performFunctionPluginFailureCatch(
        _ failure: NexaDevPluginFailure,
        arms: [Any],
        scope: String,
        locals: [String: Any]
    ) -> NexaDevFunctionFlow? {
        for rawArm in arms {
            guard let arm = rawArm as? [String: Any],
                  arm["namespace"] as? String == failure.namespace,
                  arm["error_type"] as? String == failure.errorType,
                  arm["variant"] as? String == failure.variant
            else { continue }
            var catchLocals = locals
            for tuple in arm["parameters"] as? [[Any]] ?? [] where tuple.count >= 2 {
                guard let name = tuple[0] as? String, let property = tuple[1] as? String else { continue }
                catchLocals[name] = failure.payload[property] ?? NSNull()
            }
            return performFunctionActions(arm["body"] as? [Any] ?? [], scope: scope, locals: catchLocals)
        }
        return nil
    }

    func performFunctionAsync(
        _ actions: [Any],
        scope: String,
        locals: [String: Any]
    ) async throws -> NexaDevFunctionFlow {
        var functionLocals = locals
        for action in actions {
            guard let tagged = action as? [String: Any] else { continue }
            if let binding = tagged[NexaDevActionKind.letBinding] as? [String: Any],
               let name = binding["name"] as? String,
               let value = binding["value"] {
                functionLocals[name] = try await evaluateAsync(value, locals: functionLocals, scope: scope)
            } else if let returned = tagged[NexaDevActionKind.returnAction] as? [String: Any],
                      let value = returned["value"] {
                return .returned(try await evaluateAsync(value, locals: functionLocals, scope: scope))
            } else if let branch = tagged[NexaDevActionKind.ifAction] as? [String: Any],
                      let condition = branch["condition"] {
                let value = try await evaluateAsync(condition, locals: functionLocals, scope: scope)
                let selected = truthy(value)
                    ? branch["then_branch"] as? [Any]
                    : branch["else_branch"] as? [Any]
                let flow = try await performFunctionAsync(selected ?? [], scope: scope, locals: functionLocals)
                switch flow {
                case .normal: break
                case .returned, .break, .continue: return flow
                }
            } else if let tryCatch = tagged[NexaDevActionKind.tryCatch] as? [String: Any] {
                do {
                    let flow = try await performFunctionAsync(
                        tryCatch["body"] as? [Any] ?? [],
                        scope: scope,
                        locals: functionLocals
                    )
                    switch flow {
                    case .normal: break
                    case .returned, .break, .continue: return flow
                    }
                } catch is CancellationError {
                    throw CancellationError()
                } catch let failure as NexaDevPluginFailure {
                    if let flow = try await performFunctionPluginFailureCatchAsync(
                        failure,
                        arms: tryCatch["error_catches"] as? [Any] ?? [],
                        scope: scope,
                        locals: functionLocals
                    ) {
                        switch flow {
                        case .normal: break
                        case .returned, .break, .continue: return flow
                        }
                    } else if let catchBody = tryCatch["catch_body"] as? [Any] {
                        let flow = try await performFunctionAsync(catchBody, scope: scope, locals: functionLocals)
                        switch flow {
                        case .normal: break
                        case .returned, .break, .continue: return flow
                        }
                    } else {
                        throw failure
                    }
                } catch {
                    if let catchBody = tryCatch["catch_body"] as? [Any] {
                        let flow = try await performFunctionAsync(catchBody, scope: scope, locals: functionLocals)
                        switch flow {
                        case .normal: break
                        case .returned, .break, .continue: return flow
                        }
                    } else {
                        throw error
                    }
                }
            } else if let expression = tagged[NexaDevActionKind.expression] {
                _ = try await evaluateAsync(expression, locals: functionLocals, scope: scope)
            } else if let loop = tagged[NexaDevActionKind.forLoop] as? [String: Any],
                      let name = loop["name"] as? String,
                      let iterable = loop["iterable"] {
                let value = try await evaluateAsync(iterable, locals: functionLocals, scope: scope)
                let items: [Any]
                if let array = value as? [Any] {
                    items = array
                } else if let set = NexaDevValueCodec.asSet(value) {
                    items = set.sorted { $0.stableOrderKey < $1.stableOrderKey }.map(\.value)
                } else {
                    items = []
                }
                iteration: for item in items {
                    var iterationLocals = functionLocals
                    iterationLocals[name] = item
                    switch try await performFunctionAsync(loop["body"] as? [Any] ?? [], scope: scope, locals: iterationLocals) {
                    case .normal, .continue: continue
                    case .break: break iteration
                    case .returned(let value): return .returned(value)
                    }
                }
            } else if let loop = tagged[NexaDevActionKind.forMap] as? [String: Any],
                      let keyName = loop["key_name"] as? String,
                      let valueName = loop["value_name"] as? String,
                      let iterable = loop["iterable"],
                      let map = try await evaluateAsync(iterable, locals: functionLocals, scope: scope) as? [String: Any] {
                iteration: for key in map.keys.sorted() {
                    var iterationLocals = functionLocals
                    iterationLocals[keyName] = key
                    iterationLocals[valueName] = map[key] ?? NSNull()
                    switch try await performFunctionAsync(loop["body"] as? [Any] ?? [], scope: scope, locals: iterationLocals) {
                    case .normal, .continue: continue
                    case .break: break iteration
                    case .returned(let value): return .returned(value)
                    }
                }
            } else if let loop = tagged[NexaDevActionKind.whileLoop] as? [String: Any],
                      let condition = loop["condition"] {
                var iterationsUntilYield = 0
                iteration: while true {
                    try Task.checkCancellation()
                    guard truthy(try await evaluateAsync(condition, locals: functionLocals, scope: scope)) else { break }
                    switch try await performFunctionAsync(loop["body"] as? [Any] ?? [], scope: scope, locals: functionLocals) {
                    case .normal, .continue: break
                    case .break: break iteration
                    case .returned(let value): return .returned(value)
                    }
                    iterationsUntilYield += 1
                    if iterationsUntilYield == nexaDevAsyncWhileYieldInterval {
                        iterationsUntilYield = 0
                        await Task.yield()
                    }
                }
            } else if tagged[NexaDevActionKind.breakAction] != nil {
                return .break
            } else if tagged[NexaDevActionKind.continueAction] != nil {
                return .continue
            }
        }
        return .normal
    }

    private func performFunctionPluginFailureCatchAsync(
        _ failure: NexaDevPluginFailure,
        arms: [Any],
        scope: String,
        locals: [String: Any]
    ) async throws -> NexaDevFunctionFlow? {
        for rawArm in arms {
            guard let arm = rawArm as? [String: Any],
                  arm["namespace"] as? String == failure.namespace,
                  arm["error_type"] as? String == failure.errorType,
                  arm["variant"] as? String == failure.variant
            else { continue }
            var catchLocals = locals
            for tuple in arm["parameters"] as? [[Any]] ?? [] where tuple.count >= 2 {
                guard let name = tuple[0] as? String, let property = tuple[1] as? String else { continue }
                catchLocals[name] = failure.payload[property] ?? NSNull()
            }
            return try await performFunctionAsync(arm["body"] as? [Any] ?? [], scope: scope, locals: catchLocals)
        }
        return nil
    }

    private func performPluginFailureCatch(
        _ failure: NexaDevPluginFailure,
        arms: [Any],
        scope: String,
        locals: [String: Any]
    ) -> NexaDevActionFlow? {
        for rawArm in arms {
            guard let arm = rawArm as? [String: Any],
                  arm["namespace"] as? String == failure.namespace,
                  arm["error_type"] as? String == failure.errorType,
                  arm["variant"] as? String == failure.variant
            else { continue }
            var catchLocals = locals
            for tuple in arm["parameters"] as? [[Any]] ?? [] where tuple.count >= 2 {
                guard let binding = tuple[0] as? String,
                      let property = tuple[1] as? String
                else { continue }
                catchLocals[binding] = failure.payload[property] ?? NSNull()
            }
            return performActions(arm["body"] as? [Any] ?? [], scope: scope, locals: catchLocals)
        }
        return nil
    }

    private func performPluginFailureCatchAsync(
        _ failure: NexaDevPluginFailure,
        arms: [Any],
        scope: String,
        locals: [String: Any]
    ) async throws -> NexaDevActionFlow? {
        for rawArm in arms {
            guard let arm = rawArm as? [String: Any],
                  arm["namespace"] as? String == failure.namespace,
                  arm["error_type"] as? String == failure.errorType,
                  arm["variant"] as? String == failure.variant
            else { continue }
            var catchLocals = locals
            for tuple in arm["parameters"] as? [[Any]] ?? [] where tuple.count >= 2 {
                guard let binding = tuple[0] as? String,
                      let property = tuple[1] as? String
                else { continue }
                catchLocals[binding] = failure.payload[property] ?? NSNull()
            }
            return try await performAsync(arm["body"] as? [Any] ?? [], scope: scope, locals: catchLocals)
        }
        return nil
    }
}

func nexaDevAnimation(_ value: Any?) -> Animation? {
    if let kind = value as? String {
        switch kind {
        case "EaseIn": return nexaDevTween(0.3, "EaseIn")
        case "EaseOut": return nexaDevTween(0.3, "EaseOut")
        case "EaseInOut": return nexaDevTween(0.3, "EaseInOut")
        case "Linear": return nexaDevTween(0.3, "Linear")
        default: return .default
        }
    }
    guard let tagged = value as? [String: Any], let (kind, payload) = tagged.first else {
        return .default
    }
    if kind == "Spring", let fields = payload as? [String: Any] {
        let response = max(fields["response"] as? Double ?? 0.5, 0.0001)
        let damping = max(fields["damping"] as? Double ?? 0.825, 0.0001)
        let stiffness = 100.0 / (response * response)
        let dampingCoefficient = 2.0 * damping * stiffness.squareRoot()
        return .interpolatingSpring(
            mass: 1,
            stiffness: stiffness,
            damping: dampingCoefficient,
            initialVelocity: 0
        )
    }
    if kind == "Tween", let fields = payload as? [String: Any] {
        let duration = min(max(fields["duration"] as? Double ?? 0.3, 0.001), 60.0)
        let delay = min(max(fields["delay"] as? Double ?? 0.0, 0.0), 60.0)
        if let easing = fields["easing"] as? [String: Any],
           let bezier = easing["CubicBezier"] as? [String: Any] {
            let x1 = bezier["x1"] as? Double ?? 0.4
            let y1 = bezier["y1"] as? Double ?? 0.0
            let x2 = bezier["x2"] as? Double ?? 0.2
            let y2 = bezier["y2"] as? Double ?? 1.0
            return Animation.timingCurve(x1, y1, x2, y2, duration: duration).delay(delay)
        }
        return nexaDevTween(duration, fields["easing"] as? String ?? "EaseInOut").delay(delay)
    }
    return nexaDevAnimation(kind)
}

private func nexaDevTween(_ duration: Double, _ easing: String) -> Animation {
    switch easing {
    case "Linear": return .linear(duration: duration)
    case "EaseIn": return .timingCurve(0.4, 0.0, 1.0, 1.0, duration: duration)
    case "EaseOut": return .timingCurve(0.0, 0.0, 0.2, 1.0, duration: duration)
    default: return .timingCurve(0.4, 0.0, 0.2, 1.0, duration: duration)
    }
}
