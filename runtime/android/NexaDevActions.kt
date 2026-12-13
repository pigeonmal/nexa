package __NEXA_PACKAGE__

import android.content.Intent
import android.net.Uri
import org.json.JSONArray
import org.json.JSONObject
import androidx.navigation.NavHostController
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.yield
import java.lang.ref.WeakReference

// Internal action-local metadata lets nested task launches inherit the native
// view that owns them without changing the app or component state scope.
internal const val NEXA_DEV_TASK_OWNER_LOCAL = "__nexa_task_owner"

internal enum class NexaDevActionFlow { Normal, Break, Continue }

private const val NEXA_DEV_ASYNC_WHILE_YIELD_INTERVAL = 10_000

internal sealed interface NexaDevFunctionFlow {
    object Normal : NexaDevFunctionFlow
    object Break : NexaDevFunctionFlow
    object Continue : NexaDevFunctionFlow
    data class Returned(val value: Any) : NexaDevFunctionFlow
}

internal fun Any?.orNullValue(): Any = this ?: JSONObject.NULL

private fun NexaDevStateStore.findScreenByName(name: String): JSONObject? {
    val screens = (module ?: snapshotModule())?.optJSONArray("screens") ?: return null
    for (i in 0 until screens.length()) {
        val s = screens.optJSONObject(i) ?: continue
        if (s.optString("name") == name) return s
    }
    return null
}

private fun NexaDevStateStore.encodeCommandTargetRoute(
    routeName: String,
    arguments: JSONArray,
    locals: Map<String, Any>,
    scope: String,
    navigatorId: String?,
): String {
    val screen = findScreenByName(routeName)
    val values = JSONObject()
    if (screen != null) {
        val parameters = screen.optJSONArray("parameters") ?: JSONArray()
        for (i in 0 until minOf(parameters.length(), arguments.length())) {
            val param = parameters.optJSONObject(i) ?: continue
            val paramName = param.optString("name")
            if (paramName.isNotEmpty()) {
                values.put(paramName, evaluate(arguments.opt(i), locals, scope))
            }
        }
    } else {
        for (i in 0 until arguments.length()) {
            values.put("arg_$i", evaluate(arguments.opt(i), locals, scope))
        }
    }
    return encodeScreenRoute(routeName, values, navigatorId = navigatorId)
}

private fun NexaDevStateStore.performNavigationAction(
    action: JSONObject,
    scope: String,
    locals: Map<String, Any>,
): Boolean {
    val navId = (locals["__nexa_navigation_stack_identity"] as? String)
        ?: resolveNavigatorIdFromScope(scope)
    val controller = resolveNavController(
        stackIdentity = navId,
        locals = locals,
        scope = scope
    )
    val push = action.optJSONObject(NexaDevActionKind.NAVIGATION_PUSH)
    if (push != null) {
        val currentModule = module ?: return true
        val screens = currentModule.optJSONArray("screens") ?: return true
        val destination = screens.optJSONObject(push.optInt("destination", -1)) ?: return true
        val parameters = destination.optJSONArray("parameters") ?: JSONArray()
        val arguments = push.optJSONArray("arguments") ?: JSONArray()
        val values = JSONObject()
        for (argumentIndex in 0 until minOf(parameters.length(), arguments.length())) {
            val parameter = parameters.optJSONObject(argumentIndex) ?: continue
            val name = parameter.optString("name")
            if (name.isNotEmpty()) {
                values.put(name, evaluate(arguments.opt(argumentIndex), locals, scope))
            }
        }
        val route = encodeScreenRoute(
            destination.optString("name"),
            values,
            navigatorId = navId,
            transition = push.optString("transition").takeIf { it.isNotEmpty() && it != "null" },
            animation = push.opt("animation"),
        )
        navigate(controller, navId, route, push.optString("presentation", "Card"), push.optJSONArray("detents"))
        return true
    }
    if (action.has(NexaDevActionKind.NAVIGATION_BACK)) {
        popNavigation(explicitController = controller, navigatorId = navId, scope = scope, locals = locals)
        return true
    }
    val backWithResult = action.optJSONObject(NexaDevActionKind.NAVIGATION_BACK_WITH_RESULT)
    if (backWithResult != null) {
        val resultValue = evaluate(backWithResult.opt("value"), locals, scope)
        completeNavigationResult(controller?.currentBackStackEntry, resultValue)
        popNavigation(explicitController = controller, navigatorId = navId, scope = scope, locals = locals)
        return true
    }
    val navCmd = action.optJSONObject(NexaDevActionKind.NAVIGATION_COMMAND)
    if (navCmd != null) {
        val pushCmd = navCmd.optJSONObject("Push")
        if (pushCmd != null) {
            val cmdNavId = resolveNavigationCommandNavigatorId(pushCmd.optString("navigator"), locals, scope)
            val cmdController = resolveNavController(stackIdentity = cmdNavId, locals = locals, scope = scope)
            val route = pushCmd.optString("route")
            val args = pushCmd.optJSONArray("arguments") ?: JSONArray()
            val targetRoute = encodeCommandTargetRoute(route, args, locals, scope, cmdNavId)
            navigate(cmdController, cmdNavId, targetRoute, pushCmd.optString("presentation", "Card"), pushCmd.optJSONArray("detents"))
            return true
        }
        val popCmd = navCmd.optJSONObject("Pop")
        if (popCmd != null || navCmd.has("Pop")) {
            val cmdNavId = resolveNavigationCommandNavigatorId(popCmd?.optString("navigator"), locals, scope)
            val cmdController = resolveNavController(stackIdentity = cmdNavId, locals = locals, scope = scope)
            popNavigation(explicitController = cmdController, navigatorId = cmdNavId, scope = scope, locals = locals)
            return true
        }
        val popToCmd = navCmd.optJSONObject("PopTo")
        if (popToCmd != null) {
            val cmdNavId = resolveNavigationCommandNavigatorId(popToCmd.optString("navigator"), locals, scope)
            val cmdController = resolveNavController(stackIdentity = cmdNavId, locals = locals, scope = scope)
            val entry = popToCmd.optString("entry")
            val inclusive = popToCmd.optBoolean("inclusive", false)
            if (cmdController != null && entry.isNotEmpty()) {
                val backStack = cmdController.currentBackStack.value
                val matched = nexaFindFirstNavigationEntry(
                    entries = backStack,
                    targetEntry = entry,
                    entryId = { bse ->
                        bse.arguments?.getString("routeData")
                            ?.let(::decodeScreenRoute)
                            ?.optString("entryId")
                    },
                    destinationRoute = { bse -> bse.destination.route },
                )
                if (matched != null) {
                    cmdController.popBackStackToEntry(matched.id, inclusive)
                }
            }
            return true
        }
        val resetCmd = navCmd.optJSONObject("Reset")
        if (resetCmd != null) {
            val cmdNavId = resolveNavigationCommandNavigatorId(resetCmd.optString("navigator"), locals, scope)
            val cmdController = resolveNavController(stackIdentity = cmdNavId, locals = locals, scope = scope)
            val route = resetCmd.optString("route")
            val args = resetCmd.optJSONArray("arguments") ?: JSONArray()
            val targetRoute = encodeCommandTargetRoute(route, args, locals, scope, cmdNavId)
            cmdController?.let { controller ->
                controller.navigate(targetRoute) {
                    popUpTo(controller.graph.startDestinationId) { inclusive = false }
                }
            }
            return true
        }
        val replaceTopCmd = navCmd.optJSONObject("ReplaceTop")
        if (replaceTopCmd != null) {
            val cmdNavId = resolveNavigationCommandNavigatorId(replaceTopCmd.optString("navigator"), locals, scope)
            val cmdController = resolveNavController(stackIdentity = cmdNavId, locals = locals, scope = scope)
            val route = replaceTopCmd.optString("route")
            val args = replaceTopCmd.optJSONArray("arguments") ?: JSONArray()
            val targetRoute = encodeCommandTargetRoute(route, args, locals, scope, cmdNavId)
            popNavigation(explicitController = cmdController, navigatorId = cmdNavId, scope = scope, locals = locals)
            cmdController?.navigate(targetRoute)
            return true
        }
        val popCountCmd = navCmd.optJSONObject("PopCount")
        if (popCountCmd != null) {
            val cmdNavId = resolveNavigationCommandNavigatorId(popCountCmd.optString("navigator"), locals, scope)
            val cmdController = resolveNavController(stackIdentity = cmdNavId, locals = locals, scope = scope)
            val count = (evaluate(popCountCmd.opt("count"), locals, scope) as? Number)?.toInt() ?: 1
            if (cmdController != null) {
                val availablePops = (cmdController.currentBackStack.value.count {
                    it.arguments?.getString("routeData") != null
                } - 1).coerceAtLeast(0)
                repeat(minOf(count.coerceAtLeast(0), availablePops)) {
                    if (!popNavigation(explicitController = cmdController, navigatorId = cmdNavId, scope = scope, locals = locals)) return true
                }
            }
            return true
        }
        val popToRootCmd = navCmd.optJSONObject("PopToRoot")
        if (popToRootCmd != null || navCmd.has("PopToRoot")) {
            val cmdNavId = resolveNavigationCommandNavigatorId(popToRootCmd?.optString("navigator"), locals, scope)
            val cmdController = resolveNavController(stackIdentity = cmdNavId, locals = locals, scope = scope)
            cmdController?.let { popNavigationToRoot(it) }
            return true
        }
        val popToRouteCmd = navCmd.optJSONObject("PopToRoute")
        if (popToRouteCmd != null) {
            val cmdNavId = resolveNavigationCommandNavigatorId(popToRouteCmd.optString("navigator"), locals, scope)
            val cmdController = resolveNavController(stackIdentity = cmdNavId, locals = locals, scope = scope)
            val targetRoute = popToRouteCmd.optString("route")
            if (cmdController != null && targetRoute.isNotEmpty()) {
                val matched = nexaFindLastNavigationEntryForRoute(
                    entries = cmdController.currentBackStack.value,
                    targetRoute = targetRoute,
                    destinationRoute = { bse -> bse.destination.route },
                    screenName = { bse ->
                        bse.arguments?.getString("routeData")
                            ?.let(::decodeScreenRoute)
                            ?.optString("screen")
                    },
                )
                if (matched != null) {
                    cmdController.popBackStackToEntry(matched.id, false)
                } else {
                    popNavigationToRoot(cmdController)
                }
            }
            return true
        }
        val selectTabCmd = navCmd.optJSONObject("SelectTab")
        if (selectTabCmd != null) {
            val target = selectTabCmd.optString("navigator")
            selectTab(target)
            return true
        }
        val selectTabIndexCmd = navCmd.optJSONObject("SelectTabIndex")
        if (selectTabIndexCmd != null) {
            val idx = (evaluate(selectTabIndexCmd.opt("index"), locals, scope) as? Number)?.toInt() ?: 0
            selectTab(idx.toString())
            return true
        }
        val openExternalCmd = navCmd.optJSONObject("OpenExternalRoute")
        if (openExternalCmd != null) {
            val uriStr = openExternalCmd.optString("uri")
            if (uriStr.isNotEmpty()) {
                val uri = Uri.parse(uriStr)
                val intent = Intent(Intent.ACTION_VIEW, uri).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                runCatching {
                    context.startActivity(intent)
                }
            }
            return true
        }
        return true
    }
    return false
}

internal fun resolveNavigationCommandNavigatorId(
    requestedNavigatorId: String?,
    locals: Map<String, Any>,
    scope: String,
): String {
    val currentNavigatorId = (locals["__nexa_navigation_stack_identity"] as? String)
        ?.takeIf(String::isNotEmpty)
        ?: resolveNavigatorIdFromScope(scope)
    return when {
        requestedNavigatorId.isNullOrEmpty() -> currentNavigatorId
        requestedNavigatorId == "app/root" -> currentNavigatorId
        else -> requestedNavigatorId
    }
}

internal fun NexaDevStateStore.perform(actions: JSONArray, scope: String, locals: Map<String, Any>) {
    performActions(actions, scope, locals)
}

internal fun NexaDevStateStore.performActions(actions: JSONArray, scope: String, locals: Map<String, Any>): NexaDevActionFlow {
    val actionLocals = locals.toMutableMap()
    for (index in 0 until actions.length()) {
        if (pendingPluginFailure != null) return NexaDevActionFlow.Normal
        val raw = actions.opt(index)
        if (raw is String) {
            if (raw == NexaDevActionKind.BREAK) return NexaDevActionFlow.Break
            if (raw == NexaDevActionKind.CONTINUE) return NexaDevActionFlow.Continue
            if (raw == NexaDevActionKind.NAVIGATION_BACK) {
                val navId = (actionLocals["__nexa_navigation_stack_identity"] as? String)
                    ?: resolveNavigatorIdFromScope(scope)
                val controller = resolveNavController(
                    stackIdentity = navId,
                    locals = actionLocals,
                    scope = scope
                )
                popNavigation(explicitController = controller, navigatorId = navId, scope = scope, locals = actionLocals)
            }
            continue
        }
        val action = raw as? JSONObject ?: continue
        if (performNavigationAction(action, scope, actionLocals)) continue
        val binding = action.optJSONObject(NexaDevActionKind.LET)
        if (binding != null) {
            val name = binding.optString("name")
            if (name.isNotEmpty()) actionLocals[name] = evaluate(binding.opt("value"), actionLocals, scope)
            continue
        }
        val assign = action.optJSONObject(NexaDevActionKind.ASSIGN)
        if (assign != null) {
            val name = assign.optString("name")
            val nextValue = evaluate(assign.opt("value"), actionLocals, scope)
            setState(name, nextValue, scope)
            actionLocals[name] = nextValue
            continue
        }
        val expression = action.opt(NexaDevActionKind.EXPRESSION)
        if (expression != null) {
            evaluate(expression, actionLocals, scope)
            continue
        }
        val branch = action.optJSONObject(NexaDevActionKind.IF)
        if (branch != null) {
            val selected = if (truthy(evaluate(branch.opt("condition"), actionLocals, scope))) {
                branch.optJSONArray("then_branch")
            } else {
                branch.optJSONArray("else_branch")
            }
            val flow = performActions(selected ?: JSONArray(), scope, actionLocals)
            if (flow != NexaDevActionFlow.Normal) return flow
            continue
        }
        val loop = action.optJSONObject(NexaDevActionKind.FOR)
        if (loop != null) {
            val name = loop.optString("name")
            val iterable = evaluate(loop.opt("iterable"), actionLocals, scope)
            val items = when (iterable) {
                is List<*> -> iterable
                is Set<*> -> iterable.toList()
                else -> emptyList<Any?>()
            }
            iteration@ for (item in items) {
                val nextLocals = actionLocals.toMutableMap()
                nextLocals[name] = item.orNullValue()
                when (performActions(loop.optJSONArray("body") ?: JSONArray(), scope, nextLocals)) {
                    NexaDevActionFlow.Break -> break@iteration
                    NexaDevActionFlow.Continue, NexaDevActionFlow.Normal -> Unit
                }
            }
            continue
        }
        val mapLoop = action.optJSONObject(NexaDevActionKind.FOR_MAP)
        if (mapLoop != null) {
            val keyName = mapLoop.optString("key_name")
            val valueName = mapLoop.optString("value_name")
            val iterable = evaluate(mapLoop.opt("iterable"), actionLocals, scope)
            val map = iterable as? Map<*, *> ?: emptyMap<Any?, Any?>()
            iteration@ for ((key, value) in map) {
                val nextLocals = actionLocals.toMutableMap()
                nextLocals[keyName] = key.orNullValue()
                nextLocals[valueName] = value.orNullValue()
                when (performActions(mapLoop.optJSONArray("body") ?: JSONArray(), scope, nextLocals)) {
                    NexaDevActionFlow.Break -> break@iteration
                    NexaDevActionFlow.Continue, NexaDevActionFlow.Normal -> Unit
                }
            }
            continue
        }
        val whileLoop = action.optJSONObject(NexaDevActionKind.WHILE)
        if (whileLoop != null) {
            var iterations = 0
            iteration@ while (iterations++ < 10_000 && truthy(evaluate(whileLoop.opt("condition"), actionLocals, scope))) {
                when (performActions(whileLoop.optJSONArray("body") ?: JSONArray(), scope, actionLocals)) {
                    NexaDevActionFlow.Break -> break@iteration
                    NexaDevActionFlow.Continue, NexaDevActionFlow.Normal -> Unit
                }
            }
            continue
        }
        val nativeAssignment = action.optJSONObject(NexaDevActionKind.NATIVE_PROPERTY_ASSIGN)
        if (nativeAssignment != null) {
            val receiver = evaluate(nativeAssignment.opt("receiver"), actionLocals, scope)
            val property = nativeAssignment.optString("property")
            val value = evaluate(nativeAssignment.opt("value"), actionLocals, scope)
            if (!NexaDevPluginBridge.writeInstanceProperty(receiver, property, value)) {
                android.util.Log.w("NexaDevRuntime", "Native property write is unsupported: $property")
            }
            continue
        }
        val subscription = action.optJSONObject(NexaDevActionKind.NATIVE_EVENT_SUBSCRIBE)
        if (subscription != null) {
            val receiver = evaluate(subscription.opt("receiver"), actionLocals, scope)
            val property = subscription.optString("property")
            if (!subscribeNativeEvent(
                receiver = receiver,
                property = property,
                actions = subscription.optJSONArray("actions") ?: JSONArray(),
                parameterNames = subscription.optJSONArray("parameters") ?: JSONArray(),
                scope = scope,
                locals = actionLocals,
            )) {
                android.util.Log.w("NexaDevRuntime", "Native event subscription is unsupported: $property")
            }
            continue
        }
        val networkSubscription = action.optJSONObject(NexaDevActionKind.NETWORK_STATUS_SUBSCRIBE)
        if (networkSubscription != null) {
            val parameter = networkSubscription.optString("parameter")
            if (parameter.isNotEmpty()) {
                subscribeNetworkStatus(
                    parameter = parameter,
                    actions = networkSubscription.optJSONArray("actions") ?: JSONArray(),
                    scope = scope,
                    locals = actionLocals,
                )
            }
            continue
        }
        val taskLaunch = action.optJSONObject(NexaDevActionKind.TASK_LAUNCH)
        if (taskLaunch != null) {
            launchNativeTask(
                handle = taskLaunch.optString("handle").takeIf { taskLaunch.has("handle") && !taskLaunch.isNull("handle") },
                executor = taskLaunch.optString("executor"),
                actions = taskLaunch.optJSONArray("actions") ?: JSONArray(),
                scope = scope,
                locals = actionLocals,
            )
            continue
        }
        val taskCancel = action.optJSONObject(NexaDevActionKind.TASK_CANCEL)
        if (taskCancel != null) {
            cancelNativeTask(scope, taskCancel.optString("handle"))
            continue
        }
        val withAnimation = action.optJSONObject(NexaDevActionKind.WITH_ANIMATION)
        if (withAnimation != null) {
            val flow = performWithAnimation(withAnimation, scope, actionLocals)
            if (flow != NexaDevActionFlow.Normal) return flow
            continue
        }
        val mutation = action.optJSONObject(NexaDevActionKind.COLLECTION_MUTATION)
        if (mutation != null) {
            mutateCollection(mutation, scope, actionLocals)
            continue
        }
        val tryCatch = action.optJSONObject(NexaDevActionKind.TRY_CATCH)
        if (tryCatch != null) {
            pendingPluginFailure = null
            val flow = performActions(tryCatch.optJSONArray("body") ?: JSONArray(), scope, actionLocals)
            if (flow != NexaDevActionFlow.Normal) return flow
            val failure = pendingPluginFailure
            pendingPluginFailure = null
            if (failure != null) {
                val caught = performPluginFailureCatch(
                    failure,
                    tryCatch.optJSONArray("error_catches") ?: JSONArray(),
                    scope,
                    actionLocals,
                )
                if (caught != null) {
                    if (caught != NexaDevActionFlow.Normal) return caught
                } else {
                    val catchBody = tryCatch.optJSONArray("catch_body")
                    if (catchBody != null) {
                        val catchFlow = performActions(catchBody, scope, actionLocals)
                        if (catchFlow != NexaDevActionFlow.Normal) return catchFlow
                    } else {
                        pendingPluginFailure = failure
                    }
                }
            }
            continue
        }
        if (action.has(NexaDevActionKind.BREAK)) return NexaDevActionFlow.Break
        if (action.has(NexaDevActionKind.CONTINUE)) return NexaDevActionFlow.Continue
    }
    return NexaDevActionFlow.Normal
}

internal fun NexaDevStateStore.performFunction(
    actions: JSONArray,
    scope: String,
    locals: Map<String, Any>,
    reuseLocals: Boolean = false,
): NexaDevFunctionFlow {
    val functionLocals = if (reuseLocals && locals is NexaDevScopedLocals) {
        locals
    } else {
        NexaDevScopedLocals(locals)
    }
    for (index in 0 until actions.length()) {
        val action = actions.optJSONObject(index) ?: continue
        val binding = action.optJSONObject(NexaDevActionKind.LET)
        if (binding != null) {
            functionLocals[binding.optString("name")] = evaluate(binding.opt("value"), functionLocals, scope)
            continue
        }
        val returned = action.optJSONObject(NexaDevActionKind.RETURN)
        if (returned != null) return NexaDevFunctionFlow.Returned(evaluate(returned.opt("value"), functionLocals, scope))
        val assignment = action.optJSONObject(NexaDevActionKind.ASSIGN)
        if (assignment != null) {
            setState(assignment.optString("name"), evaluate(assignment.opt("value"), functionLocals, scope), scope)
            continue
        }
        val expression = action.opt(NexaDevActionKind.EXPRESSION)
        if (expression != null) {
            evaluate(expression, functionLocals, scope)
            if (pendingPluginFailure != null) return NexaDevFunctionFlow.Normal
            continue
        }
        val branch = action.optJSONObject(NexaDevActionKind.IF)
        if (branch != null) {
            val selected = if (truthy(evaluate(branch.opt("condition"), functionLocals, scope))) {
                branch.optJSONArray("then_branch")
            } else branch.optJSONArray("else_branch")
            when (val flow = performFunction(selected ?: JSONArray(), scope, functionLocals)) {
                NexaDevFunctionFlow.Normal -> Unit
                else -> return flow
            }
            continue
        }
        val tryCatch = action.optJSONObject(NexaDevActionKind.TRY_CATCH)
        if (tryCatch != null) {
            pendingPluginFailure = null
            val flow = performFunction(tryCatch.optJSONArray("body") ?: JSONArray(), scope, functionLocals)
            val failure = pendingPluginFailure
            pendingPluginFailure = null
            if (failure != null) {
                val caught = performFunctionPluginFailureCatch(
                    failure,
                    tryCatch.optJSONArray("error_catches") ?: JSONArray(),
                    scope,
                    functionLocals,
                )
                if (caught != null) {
                    when (caught) {
                        NexaDevFunctionFlow.Normal -> Unit
                        else -> return caught
                    }
                } else {
                    val catchBody = tryCatch.optJSONArray("catch_body")
                    if (catchBody != null) {
                        when (val catchFlow = performFunction(catchBody, scope, functionLocals)) {
                            NexaDevFunctionFlow.Normal -> Unit
                            else -> return catchFlow
                        }
                    } else pendingPluginFailure = failure
                }
            } else when (flow) {
                NexaDevFunctionFlow.Normal -> Unit
                else -> return flow
            }
            continue
        }
        val loop = action.optJSONObject(NexaDevActionKind.FOR)
        if (loop != null) {
            val iterable = evaluate(loop.opt("iterable"), functionLocals, scope)
            val items = when (iterable) {
                is List<*> -> iterable
                is Set<*> -> iterable.toList()
                else -> emptyList<Any?>()
            }
            for (item in items) {
                val iterationLocals = NexaDevScopedLocals(functionLocals)
                iterationLocals.bind(loop.optString("name"), item.orNullValue())
                when (val flow = performFunction(loop.optJSONArray("body") ?: JSONArray(), scope, iterationLocals)) {
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Continue -> Unit
                    NexaDevFunctionFlow.Break -> break
                    is NexaDevFunctionFlow.Returned -> return flow
                }
            }
            continue
        }
        val mapLoop = action.optJSONObject(NexaDevActionKind.FOR_MAP)
        if (mapLoop != null) {
            val iterable = evaluate(mapLoop.opt("iterable"), functionLocals, scope) as? Map<*, *> ?: emptyMap<Any?, Any?>()
            for ((key, value) in iterable) {
                val iterationLocals = NexaDevScopedLocals(functionLocals)
                iterationLocals.bind(mapLoop.optString("key_name"), key.orNullValue())
                iterationLocals.bind(mapLoop.optString("value_name"), value.orNullValue())
                when (val flow = performFunction(mapLoop.optJSONArray("body") ?: JSONArray(), scope, iterationLocals)) {
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Continue -> Unit
                    NexaDevFunctionFlow.Break -> break
                    is NexaDevFunctionFlow.Returned -> return flow
                }
            }
            continue
        }
        val whileLoop = action.optJSONObject(NexaDevActionKind.WHILE)
        if (whileLoop != null) {
            var iterations = 0
            while (iterations++ < 10_000 && truthy(evaluate(whileLoop.opt("condition"), functionLocals, scope))) {
                when (val flow = performFunction(whileLoop.optJSONArray("body") ?: JSONArray(), scope, functionLocals)) {
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Continue -> Unit
                    NexaDevFunctionFlow.Break -> break
                    is NexaDevFunctionFlow.Returned -> return flow
                }
            }
            continue
        }
        if (action.has(NexaDevActionKind.BREAK)) return NexaDevFunctionFlow.Break
        if (action.has(NexaDevActionKind.CONTINUE)) return NexaDevFunctionFlow.Continue
    }
    return NexaDevFunctionFlow.Normal
}

private fun NexaDevStateStore.performFunctionPluginFailureCatch(
    failure: NexaDevPluginFailure,
    arms: JSONArray,
    scope: String,
    locals: Map<String, Any>,
): NexaDevFunctionFlow? {
    for (index in 0 until arms.length()) {
        val arm = arms.optJSONObject(index) ?: continue
        if (arm.optString("namespace") != failure.namespace ||
            arm.optString("error_type") != failure.errorType ||
            arm.optString("variant") != failure.variant
        ) continue
        val catchLocals = locals.toMutableMap()
        val parameters = arm.optJSONArray("parameters") ?: JSONArray()
        for (parameterIndex in 0 until parameters.length()) {
            val tuple = parameters.optJSONArray(parameterIndex) ?: continue
            if (tuple.length() < 2) continue
            catchLocals[tuple.optString(0)] = failure.payload[tuple.optString(1)] ?: JSONObject.NULL
        }
        return performFunction(arm.optJSONArray("body") ?: JSONArray(), scope, catchLocals)
    }
    return null
}

private fun NexaDevStateStore.launchNativeTask(
    handle: String?,
    executor: String,
    actions: JSONArray,
    scope: String,
    locals: Map<String, Any>,
) {
    val key = handle?.takeIf { it.isNotEmpty() }?.let { "$scope/task/$it" }
        ?: "$scope/task/fire-and-forget/${java.util.UUID.randomUUID()}"
    if (handle?.isNotEmpty() == true) {
        val previous = foregroundTasks.remove(key)
        if (previous != null) {
            runtimeTrace("task_cancel scope=${runtimeTraceScope(scope)}")
            previous.job.cancel()
        }
    }
    runtimeTrace("task_start executor=${executor.lowercase()} scope=${runtimeTraceScope(scope)}")
    val taskId = java.util.UUID.randomUUID().toString()
    val owner = locals[NEXA_DEV_TASK_OWNER_LOCAL] as? String
    val store = this
    val dispatcher = if (executor == "Background") Dispatchers.Default else Dispatchers.Main.immediate
    val exceptionHandler = CoroutineExceptionHandler { _, error ->
        if (error !is CancellationException) {
            android.util.Log.e("NexaDevRuntime", "Foreground task failed", error)
            reportRuntimeFailure(error)
        }
    }
    val job = eventScope.launch(context = dispatcher + exceptionHandler, start = CoroutineStart.LAZY) {
        try {
            performAsync(actions, scope, locals.toMap())
        } catch (cancellation: CancellationException) {
            throw cancellation
        } catch (error: Throwable) {
            android.util.Log.e("NexaDevRuntime", "Foreground task failed", error)
            reportRuntimeFailure(error)
        } finally {
            store.finishNativeTask(key, taskId)
        }
    }
    foregroundTasks[key] = NexaDevForegroundTask(taskId, job, owner)
    job.start()
}

private fun NexaDevStateStore.finishNativeTask(key: String, id: String) {
    val task = foregroundTasks[key] ?: return
    if (task.id == id) foregroundTasks.remove(key, task)
}

private fun NexaDevStateStore.cancelNativeTask(scope: String, handle: String) {
    if (handle.isEmpty()) return
    val key = "$scope/task/$handle"
    val task = foregroundTasks.remove(key) ?: return
    runtimeTrace("task_cancel scope=${runtimeTraceScope(scope)}")
    task.job.cancel()
}

internal fun NexaDevStateStore.clearNativeTasksOwnedBy(owner: String) {
    val selected = foregroundTasks.entries.filter { it.value.owner == owner }
    if (selected.isNotEmpty()) runtimeTrace("task_cancel owner_scope count=${selected.size}")
    for ((key, task) in selected) {
        if (foregroundTasks.remove(key, task)) task.job.cancel()
    }
}

internal fun NexaDevStateStore.clearNativeTasks(
    scope: String? = null,
    preserveNavigationResultWaiters: Boolean = false,
) {
    val prefix = scope?.let { "$it/task/" }
    val selected = foregroundTasks.entries.filter { (key, task) ->
        (prefix == null || key.startsWith(prefix)) &&
            (!preserveNavigationResultWaiters || task.job !in navigationResultWaiters)
    }
    if (selected.isNotEmpty()) {
        runtimeTrace("task_cancel scope=${scope?.let { runtimeTraceScope(it) } ?: "all"} count=${selected.size}")
    }
    for ((key, task) in selected) {
        if (foregroundTasks.remove(key, task)) task.job.cancel()
    }
}

internal fun NexaDevStateStore.devNativeEventHandler(
    actions: JSONArray,
    parameterNames: JSONArray,
    scope: String,
    locals: Map<String, Any>,
): (List<Any>) -> Unit {
    val storeReference = WeakReference(this)
    return { arguments ->
        storeReference.get()?.eventScope?.launch {
            val store = storeReference.get() ?: return@launch
            val eventLocals = locals.toMutableMap()
            for (index in 0 until minOf(parameterNames.length(), arguments.size)) {
                val name = parameterNames.optString(index)
                if (name.isNotEmpty()) eventLocals[name] = arguments[index]
            }
            try {
                store.performAsync(actions, scope, eventLocals)
            } catch (error: CancellationException) {
                throw error
            } catch (error: Throwable) {
                android.util.Log.e("NexaDevRuntime", "Native event action failed", error)
                store.reportRuntimeFailure(error)
            }
        }
    }
}

internal fun NexaDevStateStore.subscribeNativeEvent(
    receiver: Any,
    property: String,
    actions: JSONArray,
    parameterNames: JSONArray,
    scope: String,
    locals: Map<String, Any>,
): Boolean {
    val returningHandler: suspend (List<Any>) -> Any? = { arguments ->
        val eventLocals = locals.toMutableMap()
        for (i in 0 until minOf(parameterNames.length(), arguments.size)) {
            val name = parameterNames.optString(i)
            if (name.isNotEmpty()) {
                eventLocals[name] = arguments[i]
            }
        }
        when (val flow = performFunctionAsync(actions, scope, eventLocals)) {
            is NexaDevFunctionFlow.Returned -> flow.value
            else -> null
        }
    }
    if (NexaDevPluginBridge.subscribeReturningInstanceEvent(receiver, property, returningHandler)) {
        nativeEventSubscriptions.removeAll { it.receiver === receiver && it.property == property }
        nativeEventSubscriptions += NexaDevNativeEventSubscription(
            receiver = receiver,
            property = property,
            actions = actions,
            parameters = parameterNames,
            scope = scope,
            locals = locals.toMap(),
        )
        return true
    }

    val handler = devNativeEventHandler(actions, parameterNames, scope, locals)
    if (!NexaDevPluginBridge.subscribeInstanceEvent(receiver, property, handler)) return false
    nativeEventSubscriptions.removeAll { it.receiver === receiver && it.property == property }
    nativeEventSubscriptions += NexaDevNativeEventSubscription(
        receiver = receiver,
        property = property,
        actions = actions,
        parameters = parameterNames,
        scope = scope,
        locals = locals.toMap(),
    )
    return true
}

internal fun NexaDevStateStore.subscribeNetworkStatus(
    parameter: String,
    actions: JSONArray,
    scope: String,
    locals: Map<String, Any>,
) {
    val id = "$scope/$parameter"
    val parameters = JSONArray().put(parameter)
    val handler = devNativeEventHandler(actions, parameters, scope, locals)
    NexaDevNetworkStatus.subscribe(context, id) { online -> handler(listOf(online)) }
    networkStatusSubscriptions.removeAll { it.id == id }
    networkStatusSubscriptions += NexaDevNetworkStatusSubscription(
        id = id,
        parameter = parameter,
        actions = actions,
        scope = scope,
        locals = locals.toMap(),
    )
}

internal fun NexaDevStateStore.refreshNativeEventSubscriptions(module: JSONObject) {
    val previousNetwork = networkStatusSubscriptions.toList()
    networkStatusSubscriptions.clear()
    previousNetwork.forEach { NexaDevNetworkStatus.clear(it.id) }
    for (subscription in previousNetwork) {
        val replacement = networkStatusAction(module, subscription.scope, subscription.parameter) ?: continue
        subscribeNetworkStatus(
            parameter = subscription.parameter,
            actions = replacement.optJSONArray("actions") ?: JSONArray(),
            scope = subscription.scope,
            locals = subscription.locals,
        )
    }
    val previous = nativeEventSubscriptions.toList()
    nativeEventSubscriptions.clear()
    previous.forEach { NexaDevPluginBridge.clearInstanceEvent(it.receiver, it.property) }
    val candidates = mutableListOf<JSONObject>()
    collectNativeEventSubscriptions(module, candidates)
    for (subscription in previous) {
        var replacement: JSONObject? = null
        for (candidate in candidates) {
            if (candidate.optString("property") != subscription.property) continue
            val receiverExpression = candidate.opt("receiver")
            val resolved = stableNativeEventReceiver(receiverExpression, subscription.locals, subscription.scope)
            if (resolved === subscription.receiver) replacement = candidate
        }
        val next = replacement ?: continue
        subscribeNativeEvent(
            receiver = subscription.receiver,
            property = subscription.property,
            actions = next.optJSONArray("actions") ?: JSONArray(),
            parameterNames = next.optJSONArray("parameters") ?: JSONArray(),
            scope = subscription.scope,
            locals = subscription.locals,
        )
    }

    installLifecycleNativeEventSubscriptions(
        module.optJSONArray("on_appear") ?: JSONArray(),
        "app",
        emptyMap(),
    )
    val screens = module.optJSONArray("screens") ?: JSONArray()
    for ((scope, parameters) in activeScreenParameters.toMap()) {
        val screenName = scope.substringAfterLast('/')
        val screen = (0 until screens.length())
            .mapNotNull(screens::optJSONObject)
            .firstOrNull { it.optString("name") == screenName }
            ?: continue
        installLifecycleNativeEventSubscriptions(
            screen.optJSONArray("on_appear") ?: continue,
            scope,
            parameters,
        )
    }
}

private fun NexaDevStateStore.installLifecycleNativeEventSubscriptions(
    actions: JSONArray,
    scope: String,
    locals: Map<String, Any>,
) {
    for (index in 0 until actions.length()) {
        val raw = actions.opt(index) as? JSONObject ?: continue
        val kind = raw.keys().asSequence().firstOrNull() ?: continue
        val fields = raw.optJSONObject(kind) ?: continue
        when (kind) {
            NexaDevActionKind.NETWORK_STATUS_SUBSCRIBE -> {
                val parameter = fields.optString("parameter").takeIf(String::isNotEmpty) ?: continue
                val id = "$scope/$parameter"
                if (networkStatusSubscriptions.none { it.id == id }) {
                    subscribeNetworkStatus(
                        parameter = parameter,
                        actions = fields.optJSONArray("actions") ?: JSONArray(),
                        scope = scope,
                        locals = locals,
                    )
                }
            }
            NexaDevActionKind.NATIVE_EVENT_SUBSCRIBE -> {
                val receiverExpression = fields.opt("receiver") ?: continue
                val receiver = stableNativeEventReceiver(receiverExpression, locals, scope) ?: continue
                val property = fields.optString("property")
                if (nativeEventSubscriptions.any { it.receiver === receiver && it.property == property }) continue
                subscribeNativeEvent(
                    receiver = receiver,
                    property = property,
                    actions = fields.optJSONArray("actions") ?: JSONArray(),
                    parameterNames = fields.optJSONArray("parameters") ?: JSONArray(),
                    scope = scope,
                    locals = locals,
                )
            }
            NexaDevActionKind.IF -> {
                val selected = if (truthy(evaluate(fields.opt("condition"), locals, scope))) {
                    fields.optJSONArray("then_branch")
                } else {
                    fields.optJSONArray("else_branch")
                }
                if (selected != null) installLifecycleNativeEventSubscriptions(selected, scope, locals)
            }
            NexaDevActionKind.FOR -> {
                val name = fields.optString("name")
                val items = when (val iterable = evaluate(fields.opt("iterable"), locals, scope)) {
                    is List<*> -> iterable
                    is Set<*> -> iterable.toList()
                    else -> emptyList()
                }
                for (item in items) {
                    val iterationLocals = locals + (name to (item ?: org.json.JSONObject.NULL))
                    installLifecycleNativeEventSubscriptions(
                        fields.optJSONArray("body") ?: JSONArray(), scope, iterationLocals,
                    )
                }
            }
            NexaDevActionKind.FOR_MAP -> {
                val values = evaluate(fields.opt("iterable"), locals, scope) as? Map<*, *> ?: emptyMap<Any, Any>()
                for ((key, value) in values.entries.sortedBy { stringify(it.key ?: org.json.JSONObject.NULL) }) {
                    val iterationLocals = locals + mapOf(
                        fields.optString("key_name") to stringify(key ?: org.json.JSONObject.NULL),
                        fields.optString("value_name") to (value ?: org.json.JSONObject.NULL),
                    )
                    installLifecycleNativeEventSubscriptions(
                        fields.optJSONArray("body") ?: JSONArray(), scope, iterationLocals,
                    )
                }
            }
            NexaDevActionKind.WHILE -> {
                var iterations = 0
                while (iterations++ < 10_000 && truthy(evaluate(fields.opt("condition"), locals, scope))) {
                    installLifecycleNativeEventSubscriptions(
                        fields.optJSONArray("body") ?: JSONArray(), scope, locals,
                    )
                }
            }
        }
    }
}

internal fun NexaDevStateStore.clearNativeEventSubscriptions(scope: String? = null) {
    if (scope != null) activeScreenParameters.remove(scope)
    val removedNetwork = networkStatusSubscriptions.filter { scope == null || it.scope == scope }
    networkStatusSubscriptions.removeAll { scope == null || it.scope == scope }
    removedNetwork.forEach { NexaDevNetworkStatus.clear(it.id) }
    val removed = nativeEventSubscriptions.filter { scope == null || it.scope == scope }
    nativeEventSubscriptions.removeAll { scope == null || it.scope == scope }
    removed.forEach { NexaDevPluginBridge.clearInstanceEvent(it.receiver, it.property) }
}

private fun NexaDevStateStore.stableNativeEventReceiver(
    expression: Any?,
    locals: Map<String, Any>,
    scope: String,
): Any? {
    val tagged = expression as? JSONObject ?: return null
    val iterator = tagged.keys()
    if (!iterator.hasNext()) return null
    val kind = iterator.next()
    return when (kind) {
        NexaDevExprKind.STATE -> evaluate(expression, locals, scope)
        NexaDevExprKind.MEMBER -> {
            val member = tagged.optJSONObject(NexaDevExprKind.MEMBER) ?: return null
            val base = member.opt("base")
            if (stableNativeEventReceiver(base, locals, scope) == null) null else evaluate(expression, locals, scope)
        }
        else -> null
    }
}

private fun collectNativeEventSubscriptions(value: Any?, result: MutableList<JSONObject>) {
    when (value) {
        is JSONArray -> for (index in 0 until value.length()) collectNativeEventSubscriptions(value.opt(index), result)
        is JSONObject -> {
            value.optJSONObject(NexaDevActionKind.NATIVE_EVENT_SUBSCRIBE)?.let(result::add)
            val keys = value.keys()
            while (keys.hasNext()) collectNativeEventSubscriptions(value.opt(keys.next()), result)
        }
    }
}

private fun networkStatusAction(module: JSONObject, scope: String, parameter: String): JSONObject? {
    val roots = when {
        scope == "app" -> listOf("body", "on_appear", "on_active", "on_inactive", "on_background")
            .mapNotNull(module::opt)
        scope.startsWith("screen/") -> {
            val screenName = scope.substringAfterLast('/')
            val screens = module.optJSONArray("screens") ?: JSONArray()
            val screen = (0 until screens.length())
                .mapNotNull(screens::optJSONObject)
                .firstOrNull { it.optString("name") == screenName }
            screen?.let { value ->
                listOf("body", "on_appear", "on_disappear").mapNotNull(value::opt)
            } ?: emptyList()
        }
        scope.startsWith("component/") -> {
            val componentName = scope.substringAfterLast('/')
            val components = module.optJSONArray("components") ?: JSONArray()
            val component = (0 until components.length())
                .mapNotNull(components::optJSONObject)
                .firstOrNull { it.optString("name") == componentName }
            listOfNotNull(component?.opt("body"))
        }
        else -> listOf(module)
    }
    return roots.firstNotNullOfOrNull { findNetworkStatusAction(it, parameter) }
}

private fun findNetworkStatusAction(value: Any?, parameter: String): JSONObject? = when (value) {
    is JSONArray -> (0 until value.length())
        .firstNotNullOfOrNull { findNetworkStatusAction(value.opt(it), parameter) }
    is JSONObject -> {
        val subscription = value.optJSONObject(NexaDevActionKind.NETWORK_STATUS_SUBSCRIBE)
        if (subscription?.optString("parameter") == parameter) subscription
        else value.keys().asSequence()
            .firstNotNullOfOrNull { findNetworkStatusAction(value.opt(it), parameter) }
    }
    else -> null
}

internal fun NexaDevStateStore.mutateCollection(mutation: JSONObject, scope: String, locals: Map<String, Any>) {
    val name = mutation.optString("name")
    val rawArguments = mutation.optJSONArray("arguments") ?: JSONArray()
    val arguments = (0 until rawArguments.length()).map { evaluate(rawArguments.opt(it), locals, scope) }
    applyCollectionMutation(mutation, name, scope, arguments)
}

private fun NexaDevStateStore.applyCollectionMutation(
    mutation: JSONObject,
    name: String,
    scope: String,
    arguments: List<Any>,
) {
    val operation = NexaDevCollectionMutationDispatchKind.decode(mutation.optString("operation"))
        ?: return
    when (operation) {
        NexaDevCollectionMutationDispatchKind.ARRAY_APPEND -> {
            val target = (state(name, scope) as? List<*>)?.toMutableList() ?: mutableListOf<Any?>()
            if (arguments.isNotEmpty()) target.add(arguments[0])
            setState(name, target, scope)
        }
        NexaDevCollectionMutationDispatchKind.ARRAY_REMOVE_AT -> {
            val target = (state(name, scope) as? List<*>)?.toMutableList() ?: mutableListOf<Any?>()
            val index = (arguments.firstOrNull() as? Number)?.toInt() ?: -1
            if (index in 0 until target.size) target.removeAt(index)
            setState(name, target, scope)
        }
        NexaDevCollectionMutationDispatchKind.ARRAY_MOVE -> {
            val target = (state(name, scope) as? List<*>)?.toMutableList() ?: mutableListOf<Any?>()
            val from = (arguments.getOrNull(0) as? Number)?.toInt() ?: -1
            val to = (arguments.getOrNull(1) as? Number)?.toInt() ?: -1
            if (from in target.indices && to in target.indices && from != to) {
                target.add(to, target.removeAt(from))
            }
            setState(name, target, scope)
        }
        NexaDevCollectionMutationDispatchKind.ARRAY_MOVE_SUBSET -> {
            val target = (state(name, scope) as? List<*>)?.toMutableList() ?: mutableListOf<Any?>()
            val subset = arguments.getOrNull(2) as? List<*> ?: return
            val from = (arguments.getOrNull(0) as? Number)?.toInt() ?: -1
            val to = (arguments.getOrNull(1) as? Number)?.toInt() ?: -1
            if (from in subset.indices && to in subset.indices && from != to) {
                val reordered = subset.toMutableList()
                reordered.add(to, reordered.removeAt(from))
                var cursor = 0
                for (index in target.indices) {
                    if (cursor < subset.size && devValueEquals(target[index], subset[cursor])) {
                        target[index] = reordered[cursor]
                        cursor++
                    }
                }
                if (cursor == subset.size) {
                    setState(name, target, scope)
                }
            }
        }
        NexaDevCollectionMutationDispatchKind.SET_INSERT,
        NexaDevCollectionMutationDispatchKind.SET_REMOVE -> {
            val target = (state(name, scope) as? Set<*>)?.filterNotNull()?.toMutableSet() ?: mutableSetOf()
            val item = arguments.firstOrNull()
            if (item != null) {
                if (operation == NexaDevCollectionMutationDispatchKind.SET_INSERT) target.add(item) else target.remove(item)
            }
            setState(name, target, scope)
        }
        // A collection state keeps its identity: only the contents are
        // replaced, which is what the generated code does too.
        NexaDevCollectionMutationDispatchKind.REPLACE -> {
            val replacement = arguments.firstOrNull()
            if (replacement != null) {
                setState(name, replacement, scope)
            }
        }
        NexaDevCollectionMutationDispatchKind.MAP_SET,
        NexaDevCollectionMutationDispatchKind.MAP_REMOVE -> {
            val target = (state(name, scope) as? Map<*, *>)?.mapKeys { stringify(it.key ?: JSONObject.NULL) }?.toMutableMap() ?: mutableMapOf()
            val key = arguments.firstOrNull()?.let { stringify(it) }
            if (key != null) {
                if (operation == NexaDevCollectionMutationDispatchKind.MAP_SET && arguments.size > 1) {
                    target[key] = arguments[1]
                } else {
                    target.remove(key)
                }
            }
            setState(name, target, scope)
        }
        NexaDevCollectionMutationDispatchKind.MAP_CLEAR -> {
            setState(name, emptyMap<String, Any?>(), scope)
        }
    }
}

private fun devValueEquals(left: Any?, right: Any?): Boolean {
    if (left === right || left == right) return true
    if (left is JSONObject && right is JSONObject) {
        if (left.length() != right.length()) return false
        val keys = left.keys()
        while (keys.hasNext()) {
            val key = keys.next()
            if (!right.has(key) || !devValueEquals(left.opt(key), right.opt(key))) return false
        }
        return true
    }
    if (left is JSONArray && right is JSONArray) {
        if (left.length() != right.length()) return false
        return (0 until left.length()).all { devValueEquals(left.opt(it), right.opt(it)) }
    }
    return false
}

internal suspend fun NexaDevStateStore.performAsync(
    actions: JSONArray,
    scope: String,
    locals: Map<String, Any>,
): NexaDevActionFlow {
    var actionLocals = locals
    for (index in 0 until actions.length()) {
        val raw = actions.opt(index)
        if (raw is String) {
            if (raw == NexaDevActionKind.BREAK) return NexaDevActionFlow.Break
            if (raw == NexaDevActionKind.CONTINUE) return NexaDevActionFlow.Continue
            if (raw == NexaDevActionKind.NAVIGATION_BACK) {
                val navId = (actionLocals["__nexa_navigation_stack_identity"] as? String)
                    ?: resolveNavigatorIdFromScope(scope)
                val controller = resolveNavController(
                    stackIdentity = navId,
                    locals = actionLocals,
                    scope = scope
                )
                popNavigation(explicitController = controller, navigatorId = navId, scope = scope, locals = actionLocals)
            }
            continue
        }
        val action = raw as? JSONObject ?: continue
        if (performNavigationAction(action, scope, actionLocals)) continue
        val tryCatch = action.optJSONObject(NexaDevActionKind.TRY_CATCH)
        if (tryCatch != null) {
            try {
                val flow = performAsync(tryCatch.optJSONArray("body") ?: JSONArray(), scope, actionLocals)
                if (flow != NexaDevActionFlow.Normal) return flow
            } catch (cancellation: CancellationException) {
                throw cancellation
            } catch (failure: NexaDevPluginFailure) {
                val caught = performPluginFailureCatchAsync(
                    failure,
                    tryCatch.optJSONArray("error_catches") ?: JSONArray(),
                    scope,
                    actionLocals,
                )
                if (caught != null) {
                    if (caught != NexaDevActionFlow.Normal) return caught
                } else {
                    val catchBody = tryCatch.optJSONArray("catch_body")
                    if (catchBody != null) {
                        val flow = performAsync(catchBody, scope, actionLocals)
                        if (flow != NexaDevActionFlow.Normal) return flow
                    } else {
                        android.util.Log.e("NexaDevRuntime", "Async dev action failed", failure)
                        throw failure
                    }
                }
            } catch (error: Throwable) {
                android.util.Log.e("NexaDevRuntime", "Async dev action failed", error)
                val catchBody = tryCatch.optJSONArray("catch_body")
                if (catchBody != null) {
                    val flow = performAsync(catchBody, scope, actionLocals)
                    if (flow != NexaDevActionFlow.Normal) return flow
                } else {
                    throw error
                }
            }
            continue
        }
        val binding = action.optJSONObject(NexaDevActionKind.LET)
        if (binding != null) {
            val name = binding.optString("name")
            if (name.isNotEmpty()) {
                val value = evaluateAsync(binding.opt("value"), actionLocals, scope)
                actionLocals = actionLocals + (name to value)
            }
            continue
        }
        val assign = action.optJSONObject(NexaDevActionKind.ASSIGN)
        if (assign != null) {
            val name = assign.optString("name")
            val nextValue = evaluateAsync(assign.opt("value"), actionLocals, scope)
            setState(name, nextValue, scope)
            continue
        }
        val nativeAssignment = action.optJSONObject(NexaDevActionKind.NATIVE_PROPERTY_ASSIGN)
        if (nativeAssignment != null) {
            val receiver = evaluateAsync(nativeAssignment.opt("receiver"), actionLocals, scope)
            val property = nativeAssignment.optString("property")
            val value = evaluateAsync(nativeAssignment.opt("value"), actionLocals, scope)
            if (!NexaDevPluginBridge.writeInstanceProperty(receiver, property, value)) {
                android.util.Log.w("NexaDevRuntime", "Native property write is unsupported: $property")
            }
            continue
        }
        val subscription = action.optJSONObject(NexaDevActionKind.NATIVE_EVENT_SUBSCRIBE)
        if (subscription != null) {
            val receiver = evaluateAsync(subscription.opt("receiver"), actionLocals, scope)
            val property = subscription.optString("property")
            if (!subscribeNativeEvent(
                receiver = receiver,
                property = property,
                actions = subscription.optJSONArray("actions") ?: JSONArray(),
                parameterNames = subscription.optJSONArray("parameters") ?: JSONArray(),
                scope = scope,
                locals = actionLocals,
            )) {
                android.util.Log.w("NexaDevRuntime", "Native event subscription is unsupported: $property")
            }
            continue
        }
        val networkSubscription = action.optJSONObject(NexaDevActionKind.NETWORK_STATUS_SUBSCRIBE)
        if (networkSubscription != null) {
            val parameter = networkSubscription.optString("parameter")
            if (parameter.isNotEmpty()) {
                subscribeNetworkStatus(
                    parameter = parameter,
                    actions = networkSubscription.optJSONArray("actions") ?: JSONArray(),
                    scope = scope,
                    locals = actionLocals,
                )
            }
            continue
        }
        val taskLaunch = action.optJSONObject(NexaDevActionKind.TASK_LAUNCH)
        if (taskLaunch != null) {
            launchNativeTask(
                handle = taskLaunch.optString("handle").takeIf { taskLaunch.has("handle") && !taskLaunch.isNull("handle") },
                executor = taskLaunch.optString("executor"),
                actions = taskLaunch.optJSONArray("actions") ?: JSONArray(),
                scope = scope,
                locals = actionLocals,
            )
            continue
        }
        val taskCancel = action.optJSONObject(NexaDevActionKind.TASK_CANCEL)
        if (taskCancel != null) {
            cancelNativeTask(scope, taskCancel.optString("handle"))
            continue
        }
        val withAnimation = action.optJSONObject(NexaDevActionKind.WITH_ANIMATION)
        if (withAnimation != null) {
            val flow = performWithAnimation(withAnimation, scope, actionLocals)
            if (flow != NexaDevActionFlow.Normal) return flow
            continue
        }
        val branch = action.optJSONObject(NexaDevActionKind.IF)
        if (branch != null) {
            val conditionValue = evaluateAsync(branch.opt("condition"), actionLocals, scope)
            val selected = if (truthy(conditionValue)) {
                branch.optJSONArray("then_branch")
            } else {
                branch.optJSONArray("else_branch")
            }
            val flow = performAsync(selected ?: JSONArray(), scope, actionLocals)
            if (flow != NexaDevActionFlow.Normal) return flow
            continue
        }
        val expression = action.opt(NexaDevActionKind.EXPRESSION)
        if (expression != null) {
            evaluateAsync(expression, actionLocals, scope)
            continue
        }
        val loop = action.optJSONObject(NexaDevActionKind.FOR)
        if (loop != null) {
            val name = loop.optString("name")
            val iterable = evaluateAsync(loop.opt("iterable"), actionLocals, scope)
            val items = when (iterable) {
                is List<*> -> iterable
                is Set<*> -> iterable.toList()
                else -> emptyList<Any?>()
            }
            iteration@ for (item in items) {
                val nextLocals = actionLocals.toMutableMap()
                nextLocals[name] = item.orNullValue()
                when (performAsync(loop.optJSONArray("body") ?: JSONArray(), scope, nextLocals)) {
                    NexaDevActionFlow.Break -> break@iteration
                    NexaDevActionFlow.Continue, NexaDevActionFlow.Normal -> Unit
                }
            }
            continue
        }
        val mapLoop = action.optJSONObject(NexaDevActionKind.FOR_MAP)
        if (mapLoop != null) {
            val keyName = mapLoop.optString("key_name")
            val valueName = mapLoop.optString("value_name")
            val iterable = evaluateAsync(mapLoop.opt("iterable"), actionLocals, scope)
            val map = iterable as? Map<*, *> ?: emptyMap<Any?, Any?>()
            iteration@ for ((key, value) in map) {
                val nextLocals = actionLocals.toMutableMap()
                nextLocals[keyName] = key.orNullValue()
                nextLocals[valueName] = value.orNullValue()
                when (performAsync(mapLoop.optJSONArray("body") ?: JSONArray(), scope, nextLocals)) {
                    NexaDevActionFlow.Break -> break@iteration
                    NexaDevActionFlow.Continue, NexaDevActionFlow.Normal -> Unit
                }
            }
            continue
        }
        val whileLoop = action.optJSONObject(NexaDevActionKind.WHILE)
        if (whileLoop != null) {
            var iterationsUntilYield = 0
            iteration@ while (true) {
                if (!truthy(evaluateAsync(whileLoop.opt("condition"), actionLocals, scope))) break
                when (performAsync(whileLoop.optJSONArray("body") ?: JSONArray(), scope, actionLocals)) {
                    NexaDevActionFlow.Break -> break@iteration
                    NexaDevActionFlow.Continue, NexaDevActionFlow.Normal -> Unit
                }
                iterationsUntilYield++
                if (iterationsUntilYield == NEXA_DEV_ASYNC_WHILE_YIELD_INTERVAL) {
                    iterationsUntilYield = 0
                    yield()
                }
            }
            continue
        }
        val mutation = action.optJSONObject(NexaDevActionKind.COLLECTION_MUTATION)
        if (mutation != null) {
            val name = mutation.optString("name")
            val rawArguments = mutation.optJSONArray("arguments") ?: JSONArray()
            val arguments = ArrayList<Any>(rawArguments.length())
            for (argumentIndex in 0 until rawArguments.length()) {
                arguments += evaluateAsync(rawArguments.opt(argumentIndex), actionLocals, scope)
            }
            applyCollectionMutation(mutation, name, scope, arguments)
            continue
        }
        if (action.has(NexaDevActionKind.BREAK)) return NexaDevActionFlow.Break
        if (action.has(NexaDevActionKind.CONTINUE)) return NexaDevActionFlow.Continue
    }
    return NexaDevActionFlow.Normal
}

private fun NexaDevStateStore.performWithAnimation(
    block: JSONObject,
    scope: String,
    locals: Map<String, Any>,
): NexaDevActionFlow {
    val targets = block.optJSONArray("animated_states") ?: JSONArray()
    val names = (0 until targets.length()).mapNotNull { targets.optString(it).takeIf(String::isNotEmpty) }
    if (names.isEmpty()) {
        return performActions(block.optJSONArray("actions") ?: JSONArray(), scope, locals)
    }
    val previous = names.associateWith { state(it, scope) }
    for (name in names) setAnimationSpec(name, block.opt("animation"), scope)
    val flow = performActions(block.optJSONArray("actions") ?: JSONArray(), scope, locals)
    for (name in names) {
        val before = previous[name]
        val after = state(name, scope)
        val unchanged = if (before is Number && after is Number) {
            before.toDouble() == after.toDouble()
        } else {
            before == after
        }
        if (unchanged) clearAnimationSpec(name, scope)
    }
    return flow
}

internal fun NexaDevStateStore.performPluginFailureCatch(
    failure: NexaDevPluginFailure,
    arms: JSONArray,
    scope: String,
    locals: Map<String, Any>,
): NexaDevActionFlow? {
    for (index in 0 until arms.length()) {
        val arm = arms.optJSONObject(index) ?: continue
        if (arm.optString("namespace") != failure.namespace ||
            arm.optString("error_type") != failure.errorType ||
            arm.optString("variant") != failure.variant
        ) continue
        val catchLocals = locals.toMutableMap()
        val parameters = arm.optJSONArray("parameters") ?: JSONArray()
        for (parameterIndex in 0 until parameters.length()) {
            val tuple = parameters.optJSONArray(parameterIndex) ?: continue
            if (tuple.length() < 2) continue
            val binding = tuple.optString(0)
            val property = tuple.optString(1)
            catchLocals[binding] = failure.payload[property] ?: JSONObject.NULL
        }
        return performActions(arm.optJSONArray("body") ?: JSONArray(), scope, catchLocals)
    }
    return null
}

internal suspend fun NexaDevStateStore.performPluginFailureCatchAsync(
    failure: NexaDevPluginFailure,
    arms: JSONArray,
    scope: String,
    locals: Map<String, Any>,
): NexaDevActionFlow? {
    for (index in 0 until arms.length()) {
        val arm = arms.optJSONObject(index) ?: continue
        if (arm.optString("namespace") != failure.namespace ||
            arm.optString("error_type") != failure.errorType ||
            arm.optString("variant") != failure.variant
        ) continue
        val catchLocals = locals.toMutableMap()
        val parameters = arm.optJSONArray("parameters") ?: JSONArray()
        for (parameterIndex in 0 until parameters.length()) {
            val tuple = parameters.optJSONArray(parameterIndex) ?: continue
            if (tuple.length() < 2) continue
            val binding = tuple.optString(0)
            val property = tuple.optString(1)
            catchLocals[binding] = failure.payload[property] ?: JSONObject.NULL
        }
        return performAsync(arm.optJSONArray("body") ?: JSONArray(), scope, catchLocals)
    }
    return null
}

/** Interprets user class-function bodies, including returns nested in flow. */
internal suspend fun NexaDevStateStore.performFunctionAsync(
    actions: JSONArray,
    scope: String,
    locals: Map<String, Any>,
): NexaDevFunctionFlow {
    val functionLocals = locals.toMutableMap()
    for (index in 0 until actions.length()) {
        val action = actions.optJSONObject(index) ?: continue
        val binding = action.optJSONObject(NexaDevActionKind.LET)
        if (binding != null) {
            val name = binding.optString("name")
            functionLocals[name] = evaluateAsync(binding.opt("value"), functionLocals, scope)
            continue
        }
        val returned = action.optJSONObject(NexaDevActionKind.RETURN)
        if (returned != null) {
            return NexaDevFunctionFlow.Returned(evaluateAsync(returned.opt("value"), functionLocals, scope))
        }
        val branch = action.optJSONObject(NexaDevActionKind.IF)
        if (branch != null) {
            val condition = truthy(evaluateAsync(branch.opt("condition"), functionLocals, scope))
            val selected = if (condition) branch.optJSONArray("then_branch") else branch.optJSONArray("else_branch")
            when (val flow = performFunctionAsync(selected ?: JSONArray(), scope, functionLocals)) {
                NexaDevFunctionFlow.Normal -> Unit
                else -> return flow
            }
            continue
        }
        val tryCatch = action.optJSONObject(NexaDevActionKind.TRY_CATCH)
        if (tryCatch != null) {
            try {
                when (val flow = performFunctionAsync(tryCatch.optJSONArray("body") ?: JSONArray(), scope, functionLocals)) {
                    NexaDevFunctionFlow.Normal -> Unit
                    else -> return flow
                }
            } catch (cancellation: CancellationException) {
                throw cancellation
            } catch (failure: NexaDevPluginFailure) {
                val caught = performFunctionPluginFailureCatchAsync(
                    failure,
                    tryCatch.optJSONArray("error_catches") ?: JSONArray(),
                    scope,
                    functionLocals,
                )
                if (caught != null) {
                    when (caught) {
                        NexaDevFunctionFlow.Normal -> Unit
                        else -> return caught
                    }
                } else {
                    val catchBody = tryCatch.optJSONArray("catch_body")
                    if (catchBody != null) {
                        when (val flow = performFunctionAsync(catchBody, scope, functionLocals)) {
                            NexaDevFunctionFlow.Normal -> Unit
                            else -> return flow
                        }
                    } else {
                        throw failure
                    }
                }
            } catch (error: Throwable) {
                val catchBody = tryCatch.optJSONArray("catch_body")
                if (catchBody != null) {
                    when (val flow = performFunctionAsync(catchBody, scope, functionLocals)) {
                        NexaDevFunctionFlow.Normal -> Unit
                        else -> return flow
                    }
                } else {
                    throw error
                }
            }
            continue
        }
        val expression = action.opt(NexaDevActionKind.EXPRESSION)
        if (expression != null) {
            evaluateAsync(expression, functionLocals, scope)
            continue
        }
        val loop = action.optJSONObject(NexaDevActionKind.FOR)
        if (loop != null) {
            val name = loop.optString("name")
            val iterable = evaluateAsync(loop.opt("iterable"), functionLocals, scope)
            val values = when (iterable) {
                is List<*> -> iterable
                is Set<*> -> iterable.toList()
                else -> emptyList<Any?>()
            }
            for (value in values) {
                val iterationLocals = functionLocals.toMutableMap()
                iterationLocals[name] = value.orNullValue()
                when (val flow = performFunctionAsync(loop.optJSONArray("body") ?: JSONArray(), scope, iterationLocals)) {
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Continue -> Unit
                    NexaDevFunctionFlow.Break -> break
                    is NexaDevFunctionFlow.Returned -> return flow
                }
            }
            continue
        }
        val mapLoop = action.optJSONObject(NexaDevActionKind.FOR_MAP)
        if (mapLoop != null) {
            val keyName = mapLoop.optString("key_name")
            val valueName = mapLoop.optString("value_name")
            val map = evaluateAsync(mapLoop.opt("iterable"), functionLocals, scope) as? Map<*, *> ?: emptyMap<Any?, Any?>()
            for ((key, value) in map) {
                val iterationLocals = functionLocals.toMutableMap()
                iterationLocals[keyName] = key.orNullValue()
                iterationLocals[valueName] = value.orNullValue()
                when (val flow = performFunctionAsync(mapLoop.optJSONArray("body") ?: JSONArray(), scope, iterationLocals)) {
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Continue -> Unit
                    NexaDevFunctionFlow.Break -> break
                    is NexaDevFunctionFlow.Returned -> return flow
                }
            }
            continue
        }
        val whileLoop = action.optJSONObject(NexaDevActionKind.WHILE)
        if (whileLoop != null) {
            var iterationsUntilYield = 0
            while (true) {
                if (!truthy(evaluateAsync(whileLoop.opt("condition"), functionLocals, scope))) break
                when (val flow = performFunctionAsync(whileLoop.optJSONArray("body") ?: JSONArray(), scope, functionLocals)) {
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Continue -> Unit
                    NexaDevFunctionFlow.Break -> break
                    is NexaDevFunctionFlow.Returned -> return flow
                }
                iterationsUntilYield++
                if (iterationsUntilYield == NEXA_DEV_ASYNC_WHILE_YIELD_INTERVAL) {
                    iterationsUntilYield = 0
                    yield()
                }
            }
            continue
        }
        if (action.has(NexaDevActionKind.BREAK)) return NexaDevFunctionFlow.Break
        if (action.has(NexaDevActionKind.CONTINUE)) return NexaDevFunctionFlow.Continue
    }
    return NexaDevFunctionFlow.Normal
}

private suspend fun NexaDevStateStore.performFunctionPluginFailureCatchAsync(
    failure: NexaDevPluginFailure,
    arms: JSONArray,
    scope: String,
    locals: Map<String, Any>,
): NexaDevFunctionFlow? {
    for (index in 0 until arms.length()) {
        val arm = arms.optJSONObject(index) ?: continue
        if (arm.optString("namespace") != failure.namespace ||
            arm.optString("error_type") != failure.errorType ||
            arm.optString("variant") != failure.variant
        ) continue
        val catchLocals = locals.toMutableMap()
        val parameters = arm.optJSONArray("parameters") ?: JSONArray()
        for (parameterIndex in 0 until parameters.length()) {
            val tuple = parameters.optJSONArray(parameterIndex) ?: continue
            if (tuple.length() < 2) continue
            val name = tuple.optString(0)
            val property = tuple.optString(1)
            catchLocals[name] = failure.payload[property] ?: JSONObject.NULL
        }
        return performFunctionAsync(arm.optJSONArray("body") ?: JSONArray(), scope, catchLocals)
    }
    return null
}
