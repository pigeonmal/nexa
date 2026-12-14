package __NEXA_PACKAGE__

import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.compose.runtime.MutableIntState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.navigation.NavBackStackEntry
import org.json.JSONArray
import org.json.JSONObject
import java.util.Locale
import java.util.IdentityHashMap
import kotlin.math.roundToInt
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.withContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import java.util.concurrent.ConcurrentHashMap

internal data class NexaDevDiagnostic(
    val file: String,
    val line: Int,
    val column: Int,
    val message: String,
    val stackTrace: String? = null,
) {
    val isRuntimeFailure: Boolean get() = file == "<runtime>"
}

internal class NexaDevLocatedRuntimeException(
    val sourceFile: String,
    val line: Int,
    val column: Int,
    cause: Throwable,
) : RuntimeException(cause.message, cause)

private data class NexaDevSourceLocation(val file: String, val line: Int, val column: Int)

/**
 * Test-only render fence.
 *
 * A module acknowledgement only proves that the Dev IR was committed. Capture
 * tooling needs to know that the native framework has presented a frame that
 * reads the new revision, otherwise a screenshot can race the very first
 * recomposition. Arming records the committed revision and module generation;
 * the root composable reports the next frame it renders at that generation, and
 * only then does the fence emit.
 */
internal class NexaDevFrameFence {
    // Report one rendered frame for each installed revision so `nexa dev`
    // can measure commit-to-present latency without a test harness.
    @Volatile var enabled = true

    private val lock = Any()
    private var pendingRevision: String? = null
    private var pendingGeneration = 0
    @Volatile private var pendingCompositionRequest = -1
    private var frameCounter = 0L

    /**
     * Read by the root composition. Advancing this token schedules a Compose
     * pass even when a scoped patch intentionally leaves moduleRevision alone.
     */
    var compositionRequest by mutableIntStateOf(0)
        private set

    @Volatile var onPresented: ((String, Long) -> Unit)? = null

    fun arm(revision: String, generation: Int) {
        synchronized(lock) {
            if (!enabled) return
            pendingRevision = revision
            pendingGeneration = generation
            compositionRequest++
            pendingCompositionRequest = compositionRequest
        }
    }

    /** Avoid posting a main-loop callback on ordinary draws with no pending frame. */
    fun needsPresentationCheck(compositionRequest: Int): Boolean =
        enabled && pendingCompositionRequest == compositionRequest

    fun presented(generation: Int, compositionRequest: Int): Boolean {
        val revision: String
        val frameId: Long
        synchronized(lock) {
            if (!enabled) return false
            val expected = pendingRevision ?: return false
            if (pendingGeneration != generation) return false
            if (pendingCompositionRequest != compositionRequest) return false
            pendingRevision = null
            pendingCompositionRequest = -1
            revision = expected
            frameId = ++frameCounter
        }
        onPresented?.invoke(revision, frameId)
        return true
    }

    fun reset() {
        synchronized(lock) {
            pendingRevision = null
            pendingGeneration = 0
            pendingCompositionRequest = -1
        }
    }
}

private fun sourceLocation(fields: JSONObject): NexaDevSourceLocation? {
    val file = fields.optString("source_file").takeIf(String::isNotBlank) ?: return null
    val span = fields.optJSONObject("source_span") ?: return null
    val line = span.optInt("line", 0)
    val column = span.optInt("column", 0)
    return if (line > 0 && column > 0) NexaDevSourceLocation(file, line, column) else null
}

private fun NexaDevPluginFailure.attachSourceLocation(location: NexaDevSourceLocation) {
    // Keep the first (innermost) call site while nested Located expressions
    // propagate this same plugin failure through their outer expressions.
    if (sourceFile != null) return
    sourceFile = location.file
    sourceLine = location.line
    sourceColumn = location.column
}

private fun locateExpressionFailure(fields: JSONObject, error: Throwable): Throwable {
    if (error is NexaDevLocatedRuntimeException || error is CancellationException) return error
    val location = sourceLocation(fields) ?: return error
    if (error is NexaDevPluginFailure) {
        error.attachSourceLocation(location)
        return error
    }
    return NexaDevLocatedRuntimeException(location.file, location.line, location.column, error)
}

private fun attachPendingPluginFailureLocation(fields: JSONObject, failure: NexaDevPluginFailure?) {
    val location = sourceLocation(fields) ?: return
    failure?.attachSourceLocation(location)
}

internal data class NexaDevNativeEventSubscription(
    val receiver: Any,
    val property: String,
    var actions: JSONArray,
    var parameters: JSONArray,
    val scope: String,
    val locals: Map<String, Any>,
)

internal data class NexaDevNetworkStatusSubscription(
    val id: String,
    val parameter: String,
    var actions: JSONArray,
    val scope: String,
    val locals: Map<String, Any>,
)

/** Stable debug-runtime handle for one reusable `.nx` component instance. */
internal class NexaDevComponentRef(
    val componentName: String,
    val identity: String,
) {
    var attachedScope: String? = null
        private set
    var attachedParameters: Map<String, Any> = emptyMap()
        private set

    fun attach(scope: String, parameters: Map<String, Any>) {
        attachedScope = scope
        // The renderer creates a fresh argument map for each component call
        // and does not mutate it after attachment; retain it directly instead
        // of copying the map on every recomposition.
        attachedParameters = parameters
    }

    fun detach() {
        attachedScope = null
        attachedParameters = emptyMap()
    }
}

/** Runtime value for an interpreted Nexa class; its source-visible fields are immutable. */
internal data class NexaDevUserClassInstance(val className: String, val fields: Map<String, Any>)

/** Type-erased SQL row used only by the debug interpreter. */
internal data class NexaDevDynamicRow(val fields: Map<String, Any>)

/**
 * Lexical scope used by the DevRuntime evaluator. Function calls and closure
 * iterations usually bind only a handful of names; copying every outer local
 * for each binding made collection transforms allocate in proportion to the
 * number of rows. This overlay keeps reads O(scope depth) and writes local.
 */
internal class NexaDevScopedLocals(
    private val parent: Map<String, Any>,
) : AbstractMutableMap<String, Any>() {
    private val bindings = HashMap<String, Any>(4)

    override fun get(key: String): Any? = bindings[key] ?: parent[key]

    override fun containsKey(key: String): Boolean = bindings.containsKey(key) || parent.containsKey(key)

    override fun put(key: String, value: Any): Any? = bindings.put(key, value)

    override fun remove(key: String): Any? = bindings.remove(key)

    override fun clear() = bindings.clear()

    override val entries: MutableSet<MutableMap.MutableEntry<String, Any>>
        get() {
            val merged = LinkedHashMap(parent)
            merged.putAll(bindings)
            return merged.entries
        }

    fun bind(key: String, value: Any) {
        bindings[key] = value
    }
}

internal data class NexaDevForegroundTask(
    val id: String,
    val job: Job,
    val owner: String?,
)

internal fun nexaDevStateStorageKey(name: String, scope: String, hasScopedValue: Boolean): String {
    val scopedKey = "$scope/state/$name"
    val isScreenScope = scope.startsWith("screen/") || scope.contains("/screen/")
    return if (hasScopedValue || !isScreenScope) scopedKey else "app/state/$name"
}

internal class NexaDevStateStore(internal val context: Context) {
    private val mainHandler = Handler(Looper.getMainLooper())
    internal val eventScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    internal val foregroundTasks = ConcurrentHashMap<String, NexaDevForegroundTask>()
    private val values = NexaDevStateSlots()
    private val stateCommandRevisions = mutableMapOf<String, Int>()
    /** Native component handles persist separately from hot-reload state. */
    internal val componentRefs = mutableMapOf<String, Any>()
    internal val animationSpecs = mutableStateMapOf<String, androidx.compose.animation.core.FiniteAnimationSpec<Float>>()
    internal var typeSignatures = mutableMapOf<String, String>()
    internal var functions = mutableMapOf<String, JSONObject>()
    private val functionRevisions = HashMap<String, MutableIntState>()
    private val expressionPrograms = ConcurrentHashMap<JSONObject, NexaDevExpressionProgram>()
    private val uncompiledExpressions = ConcurrentHashMap.newKeySet<JSONObject>()
    private val nodeKinds = IdentityHashMap<JSONObject, NexaDevNodeTag>()
    private val functionPrograms = ConcurrentHashMap<String, NexaDevFunctionProgram>()
    private val uncompiledFunctions = ConcurrentHashMap.newKeySet<String>()
    @Volatile private var stableIdentities: List<NexaDevStableIdentity>? = null
    private var nodeIdentityByObject = IdentityHashMap<JSONObject, String>()
    internal var classTypes = mutableMapOf<String, JSONObject>()
    internal var moduleValues = mutableMapOf<String, Any>()
    private var moduleValueSignatures = mutableMapOf<String, String>()
    internal var structs = mutableMapOf<String, JSONArray>()
    internal var enumCases = mutableMapOf<String, List<String>>()
    internal val activeFunctions = mutableSetOf<String>()
    var module by mutableStateOf<JSONObject?>(null)
        private set
    @Volatile private var currentModule: JSONObject? = null

    fun stableNodeIdentity(node: JSONObject): String? = nodeIdentityByObject[node]

    /** Return the prebound exhaustive tag for a node, decoding once on a miss. */
    fun nodeKind(node: JSONObject): NexaDevNodeTag? {
        nodeKinds[node]?.let { return it }
        val keys = node.keys()
        if (!keys.hasNext()) return null
        return NexaDevNodeTag.decode(keys.next())?.also { nodeKinds[node] = it }
    }

    private fun nodeIdentityIndex(
        module: JSONObject,
        identities: List<NexaDevStableIdentity>,
    ): IdentityHashMap<JSONObject, String>? {
        val result = IdentityHashMap<JSONObject, String>(identities.size)
        var expectedCount = 0
        for (identity in identities) {
            if (identity.kind != NexaDevIdentityKind.Node) continue
            expectedCount++
            val stableId = identity.id
            val path = identity.path ?: return null
            var value: Any? = module
            for (segment in path) {
                value = when (val current = value) {
                    is JSONObject -> current.opt(segment).takeUnless { it === JSONObject.NULL }
                    is JSONArray -> segment.toIntOrNull()?.let { current.opt(it) }
                    else -> null
                } ?: return null
            }
            val node = value as? JSONObject ?: return null
            result[node] = stableId
        }
        return result.takeIf { it.size == expectedCount }
    }

    private fun installNodeIdentityIndex(module: JSONObject, identities: List<NexaDevStableIdentity>) {
        stableIdentities = identities
        val index = nodeIdentityIndex(module, identities)
        if (index != null) {
            nodeIdentityByObject = index
        } else {
            nodeIdentityByObject = IdentityHashMap()
            if (identities.any { it.kind == NexaDevIdentityKind.Node }) {
                android.util.Log.w(
                    "NexaDevRuntime",
                    "Could not resolve stable node paths; using positional identities",
                )
            }
        }
    }
    var appLifecycleEpoch by mutableIntStateOf(0)
        private set
    var diagnostics by mutableStateOf<List<NexaDevDiagnostic>>(emptyList())
        private set
    @Volatile var openEditorHandler: ((NexaDevDiagnostic) -> Unit)? = null
    var performanceOverlayEnabled by mutableStateOf(false)
    /** Disabled by default; the dev console can opt into value-free trace events. */
    @Volatile var runtimeTraceEnabled = false
    var navigationEpoch by mutableIntStateOf(0)
        private set
    @Volatile var currentNavController: androidx.navigation.NavHostController? = null
    private val navControllers = java.util.concurrent.ConcurrentHashMap<String, androidx.navigation.NavHostController>()
    private val controllerOrder = java.util.concurrent.CopyOnWriteArrayList<String>()

    fun registerNavController(id: String, controller: androidx.navigation.NavHostController) {
        navControllers[id] = controller
        controllerOrder.remove(id)
        controllerOrder.add(id)
        currentNavController = controller
    }

    fun unregisterNavController(id: String, controller: androidx.navigation.NavHostController) {
        navControllers.remove(id, controller)
        controllerOrder.remove(id)
        if (currentNavController === controller) {
            currentNavController = controllerOrder.lastOrNull()?.let { navControllers[it] }
        }
    }

    private val tabListeners = java.util.concurrent.CopyOnWriteArrayList<(String) -> Unit>()

    fun registerTabListener(listener: (String) -> Unit): () -> Unit {
        tabListeners.add(listener)
        return { tabListeners.remove(listener) }
    }

    fun selectTab(target: String): Boolean {
        if (target.isEmpty()) return false
        tabListeners.forEach { it(target) }
        return true
    }

    fun resolveNavController(
        stackIdentity: String? = null,
        locals: Map<String, Any>? = null,
        scope: String? = null
    ): androidx.navigation.NavHostController? {
        if (stackIdentity != null) {
            if (stackIdentity.isEmpty()) return null
            return navControllers[stackIdentity]
                ?: (locals?.get("__nexa_navigation_controller") as? androidx.navigation.NavHostController)
                    ?.takeIf {
                        (locals?.get("__nexa_navigation_stack_identity") as? String) == stackIdentity
                    }
        }
        val localId = locals?.get("__nexa_navigation_stack_identity") as? String
        if (localId != null) {
            return if (localId.isNotEmpty()) navControllers[localId] else null
        }
        if (scope != null) {
            if (scope.startsWith("navigator/")) {
                val afterPrefix = scope.removePrefix("navigator/")
                val entryIndex = afterPrefix.indexOf("/entry/")
                val navId = if (entryIndex != -1) afterPrefix.substring(0, entryIndex) else afterPrefix
                return navControllers[navId]
            }
            if (navControllers.containsKey(scope)) {
                return navControllers[scope]
            }
        }
        if (scope == "app" || scope == null) {
            return (locals?.get("__nexa_navigation_controller") as? androidx.navigation.NavHostController)
                ?: navControllers["app"]
        }
        return null
    }

    private val pendingNavigationResults = mutableMapOf<String, CompletableDeferred<Any>>()
    internal val navigationResultWaiters: MutableSet<Job> = ConcurrentHashMap.newKeySet()
    private val trackedNavigationScopes = mutableSetOf<String>()

    fun trackNavigationScope(entry: NavBackStackEntry, scope: String) {
        if (!trackedNavigationScopes.add(entry.id)) return
        entry.lifecycle.addObserver(LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_DESTROY) {
                trackedNavigationScopes.remove(entry.id)
                clearScope(scope)
            }
        })
    }

    suspend fun pushNavigationForResult(
        destinationIndex: Int,
        rawArguments: JSONArray,
        locals: Map<String, Any>,
        scope: String
    ): Any {
        val currentModule = module ?: return JSONObject.NULL
        val screens = currentModule.optJSONArray("screens") ?: return JSONObject.NULL
        val destination = screens.optJSONObject(destinationIndex) ?: return JSONObject.NULL
        val parameters = destination.optJSONArray("parameters") ?: JSONArray()
        val values = JSONObject()
        for (argumentIndex in 0 until minOf(parameters.length(), rawArguments.length())) {
            val parameter = parameters.optJSONObject(argumentIndex) ?: continue
            val name = parameter.optString("name")
            if (name.isNotEmpty()) {
                values.put(name, evaluate(rawArguments.opt(argumentIndex), locals, scope))
            }
        }
        val navId = (locals["__nexa_navigation_stack_identity"] as? String)
            ?: resolveNavigatorIdFromScope(scope)
        val waiter = currentCoroutineContext()[Job]
        val route = encodeScreenRoute(destination.optString("name"), values, navigatorId = navId)
        val deferred = CompletableDeferred<Any>()
        if (waiter != null) navigationResultWaiters.add(waiter)
        try {
            return withContext(Dispatchers.Main.immediate) {
                val controller = resolveNavController(stackIdentity = navId, locals = locals, scope = scope)
                    ?: return@withContext JSONObject.NULL
                val previousEntry = controller.currentBackStackEntry
                controller.navigate(route)
                val entry = controller.currentBackStackEntry
                    ?.takeIf { it !== previousEntry }
                    ?: return@withContext JSONObject.NULL
                val lifecycle = entry.lifecycle
                val observer = LifecycleEventObserver { _, event ->
                    if (event == Lifecycle.Event.ON_DESTROY) deferred.complete(JSONObject.NULL)
                }
                lifecycle.addObserver(observer)
                pendingNavigationResults[entry.id] = deferred
                try {
                    deferred.await()
                } finally {
                    lifecycle.removeObserver(observer)
                    pendingNavigationResults.remove(entry.id)
                }
            }
        } finally {
            if (waiter != null) navigationResultWaiters.remove(waiter)
        }
    }

    fun completeNavigationResult(entry: NavBackStackEntry?, value: Any) {
        if (entry != null) pendingNavigationResults[entry.id]?.complete(value)
    }

    val presentedRoutes = mutableStateMapOf<String, NexaDevPresentedRoute>()

    fun navigate(
        controller: androidx.navigation.NavHostController?,
        navigatorId: String?,
        route: String,
        presentation: String,
        detents: JSONArray?,
    ) {
        if (presentation == "Card") {
            controller?.navigate(route)
            return
        }
        if (navigatorId == null || controller == null) return
        dismissNavigationPresentation(navigatorId)
        presentedRoutes[navigatorId] = NexaDevPresentedRoute(
            route, "$navigatorId/modal/${java.util.UUID.randomUUID()}", presentation,
            detents?.let { values -> List(values.length()) { values.getDouble(it).toFloat() } }.orEmpty(),
        )
    }

    fun dismissNavigationPresentation(navigatorId: String) {
        val presented = presentedRoutes.remove(navigatorId) ?: return
        dismissNavigationPresentation(presented.stackIdentity)
    }

    private fun presentationParent(navigatorId: String?): String? =
        presentedRoutes.entries.firstOrNull { it.value.stackIdentity == navigatorId }?.key

    fun popNavigation(
        explicitController: androidx.navigation.NavHostController? = null,
        navigatorId: String? = null,
        scope: String? = null,
        locals: Map<String, Any>? = null
    ): Boolean {
        val controller = explicitController ?: resolveNavController(navigatorId, locals, scope)
        if (controller != null) {
            try {
                if (controller.previousBackStackEntry != null) {
                    return controller.popBackStack()
                }
            } catch (_: Throwable) {}
        }
        val parent = presentationParent(navigatorId ?: locals?.get("__nexa_navigation_stack_identity") as? String)
            ?: return false
        dismissNavigationPresentation(parent)
        return true
    }

    var languageOverride by mutableStateOf<String?>(
        context.getSharedPreferences("dev.nexa.locale.v1", Context.MODE_PRIVATE).getString("override", null)
    )
        private set
    var moduleRevision by mutableIntStateOf(0)
        internal set
    /** Advances only for a newly installed module or committed source patch. */
    var moduleGeneration by mutableIntStateOf(0)
        internal set

    fun updateLanguageOverride(code: String?) {
        val preferences = context.getSharedPreferences("dev.nexa.locale.v1", Context.MODE_PRIVATE)
        preferences.edit().apply {
            if (code == null) remove("override") else putString("override", code)
        }.apply()
        languageOverride = code
        navigationEpoch++
        moduleRevision++
    }
    private var navigationRoot: String? = null
    private var navigationScreensSignature: String? = null
    internal val nativeEventSubscriptions = mutableListOf<NexaDevNativeEventSubscription>()
    internal val networkStatusSubscriptions = mutableListOf<NexaDevNetworkStatusSubscription>()
    internal val activeScreenParameters = mutableMapOf<String, Map<String, Any>>()
    internal val frameFence = NexaDevFrameFence()
    internal var pendingPluginFailure: NexaDevPluginFailure? = null
    private var hasInstalledModule = false
    private var hotTranslations: Map<String, Map<String, NexaDevValue>> = emptyMap()
    /** Screen declarations patched independently from the published root module. */
    private val screenOverrides = androidx.compose.runtime.mutableStateMapOf<String, JSONObject>()
    /** Full-install screen index used when routes resolve by declaration name. */
    private var screenDeclarationsByName: MutableMap<String, JSONObject> = mutableMapOf()
    private var componentDeclarationsByName: Map<String, JSONObject> = emptyMap()

    fun screenDeclaration(name: String, fallback: JSONObject? = null): JSONObject? =
        screenOverrides[name] ?: screenDeclarationsByName[name] ?: fallback

    fun componentDeclaration(name: String): JSONObject? = componentDeclarationsByName[name]

    fun dispose() {
        clearNativeTasks()
        clearNativeEventSubscriptions()
        componentRefs.clear()
        nodeKinds.clear()
        screenOverrides.clear()
        screenDeclarationsByName.clear()
        componentDeclarationsByName = emptyMap()
        eventScope.cancel()
    }

    fun installTranslations(translations: Map<String, Map<String, NexaDevValue>>) {
        hotTranslations = translations
    }

    private fun applyResourceDelta(
        replacements: List<NexaDevResourceReplacement>,
        removals: List<NexaDevResourceId>,
    ) {
        if (replacements.isEmpty() && removals.isEmpty()) return
        val nextTranslations = hotTranslations.toMutableMap()
        val copiedLocales = mutableMapOf<String, MutableMap<String, NexaDevValue>>()
        fun writableLocale(locale: String): MutableMap<String, NexaDevValue> =
            copiedLocales.getOrPut(locale) {
                nextTranslations[locale].orEmpty().toMutableMap().also { nextTranslations[locale] = it }
            }
        for (id in removals) {
            if (id.kind != NexaDevResourceKind.Translation) continue
            writableLocale(id.namespace).remove(id.name)
        }
        for (replacement in replacements) {
            if (replacement.id.kind != NexaDevResourceKind.Translation) continue
            val value = replacement.value as? NexaDevResourceValue.Translation ?: continue
            writableLocale(replacement.id.namespace)[replacement.id.name] = value.value
        }
        hotTranslations = nextTranslations.mapValues { (locale, values) -> copiedLocales[locale]?.toMap() ?: values }
    }

    fun localizedText(
        key: String,
        fallback: String,
        sourceExpression: Any? = null,
        locals: Map<String, Any> = emptyMap(),
        scope: String = "app",
    ): String {
        val override = languageOverride
        val locale = override
            ?.let(Locale::forLanguageTag)
            ?: Locale.getDefault()
        val language = locale.toLanguageTag().replace('_', '-')
        val baseLanguage = locale.language
        val localized = hotTranslations[language]?.get(key)
            ?: hotTranslations[baseLanguage]?.get(key)
            ?: return fallback
        val arguments = localizedArguments(sourceExpression, locals, scope)
        val count = arguments.firstOrNull { it.first == "count" }?.second?.let { number(it).toInt() }
        val template = when (localized) {
            is NexaDevValue.StringValue -> localized.value
            is NexaDevValue.ObjectValue -> {
                val category = pluralCategory(count ?: 0, baseLanguage)
                localized.values[category]?.stringValue?.takeIf(String::isNotEmpty)
                    ?: localized.values["other"]?.stringValue?.takeIf(String::isNotEmpty)
                    ?: fallback
            }
            else -> fallback
        }
        return arguments.fold(template) { value, (name, _, formatted) ->
            value.replace("{$name}", formatted)
        }
    }

    private fun localizedInterpolationText(
        sourceExpression: Any,
        locals: Map<String, Any>,
        scope: String,
    ): String {
        val expression = sourceExpression as? JSONObject
            ?: return stringify(evaluate(sourceExpression, locals, scope))
        val parts = expression.optJSONArray(NexaDevExprKind.INTERPOLATION)
            ?: return stringify(evaluate(sourceExpression, locals, scope))
        return buildString {
            for (index in 0 until parts.length()) {
                val part = parts.optJSONObject(index) ?: continue
                when {
                    part.has("Literal") -> append(part.optString("Literal"))
                    part.has("Value") -> {
                        part.opt("Value")?.let { raw ->
                            append(localizedArgumentText(raw, evaluate(raw, locals, scope)))
                        }
                    }
                }
            }
        }
    }

    private fun localizedArguments(
        sourceExpression: Any?,
        locals: Map<String, Any>,
        scope: String,
    ): List<Triple<String, Any, String>> {
        val expression = sourceExpression as? JSONObject ?: return emptyList()
        val parts = expression.optJSONArray(NexaDevExprKind.INTERPOLATION) ?: return emptyList()
        return buildList {
            for (index in 0 until parts.length()) {
                val raw = parts.optJSONObject(index)?.opt("Value") ?: continue
                val value = evaluate(raw, locals, scope)
                add(Triple(localizedArgumentName(raw, size), value, localizedArgumentText(raw, value)))
            }
        }
    }

    private fun localizedArgumentText(expression: Any, value: Any): String =
        when ((expression as? JSONObject)?.let(::localizedNumericType)) {
            "Float32" -> String.format(Locale.getDefault(), "%f", (value as? Number)?.toFloat() ?: 0f)
            "Float64" -> String.format(Locale.getDefault(), "%f", (value as? Number)?.toDouble() ?: 0.0)
            else -> stringify(value)
        }

    private fun localizedNumericType(expression: JSONObject): String? {
        val iterator = expression.keys()
        if (!iterator.hasNext()) return null
        val kind = iterator.next()
        val payload = expression.opt(kind)
        return when (kind) {
            NexaDevExprKind.NUMBER -> (payload as? JSONObject)?.optString("ty")
            NexaDevExprKind.STATE, NexaDevExprKind.ANIMATED_STATE, NexaDevExprKind.LOCAL -> {
                val fields = payload as? JSONArray ?: return null
                localizedNumericTypeName(fields.opt(1))
            }
            NexaDevExprKind.MEMBER -> localizedNumericTypeName((payload as? JSONObject)?.opt("field_type"))
            NexaDevExprKind.INDEX -> localizedNumericTypeName((payload as? JSONObject)?.opt("element_type"))
            NexaDevExprKind.CALL, NexaDevExprKind.NATIVE_CALL, NexaDevExprKind.TIME_CALL -> localizedNumericTypeName((payload as? JSONObject)?.opt("return_type"))
            NexaDevExprKind.CONDITIONAL -> localizedNumericTypeName((payload as? JSONObject)?.opt("value_type"))
            NexaDevExprKind.SELECTION -> localizedNumericTypeName((payload as? JSONObject)?.opt("value_type"))
            NexaDevExprKind.ADD -> (payload as? JSONArray)?.optString(2)
            NexaDevExprKind.ARITHMETIC, NexaDevExprKind.NEGATE -> (payload as? JSONObject)?.optString("ty")
            else -> null
        }?.takeIf { it == "Float32" || it == "Float64" }
    }

    private fun localizedNumericTypeName(type: Any?): String? = when (type) {
        is String -> type
        is JSONObject -> type.optString("Numeric").takeIf(String::isNotEmpty)
        else -> null
    }

    private fun localizedArgumentName(raw: Any, index: Int): String {
        val expression = raw as? JSONObject ?: return "value${index + 1}"
        val iterator = expression.keys()
        if (!iterator.hasNext()) return "value${index + 1}"
        return when (val kind = iterator.next()) {
            NexaDevExprKind.STATE, NexaDevExprKind.ANIMATED_STATE -> {
                val payload = expression.optJSONArray(kind) ?: return "value${index + 1}"
                payload.optString(0).substringAfterLast("::")
            }
            NexaDevExprKind.MEMBER -> expression.optJSONObject(kind)?.optString("name")?.takeIf(String::isNotEmpty)
                ?: "value${index + 1}"
            else -> "value${index + 1}"
        }
    }

    private fun pluralCategory(count: Int, language: String): String {
        val n = kotlin.math.abs(count)
        return when (language) {
            "ar" -> when {
                n == 0 -> "zero"
                n == 1 -> "one"
                n == 2 -> "two"
                n % 100 in 3..10 -> "few"
                n % 100 in 11..99 -> "many"
                else -> "other"
            }
            "ru", "uk", "be" -> when {
                n % 10 == 1 && n % 100 != 11 -> "one"
                n % 10 in 2..4 && n % 100 !in 12..14 -> "few"
                n % 10 == 0 || n % 100 in 11..14 -> "many"
                else -> "other"
            }
            "pl" -> when {
                n == 1 -> "one"
                n % 10 in 2..4 && n % 100 !in 12..14 -> "few"
                else -> "many"
            }
            "cs", "sk" -> when (n) {
                1 -> "one"
                in 2..4 -> "few"
                else -> "other"
            }
            "fr", "pt" -> if (n <= 1) "one" else "other"
            else -> if (n == 1) "one" else "other"
        }
    }

    private fun stateShapeSignature(type: Any?, enumCases: Map<String, List<String>>): String {
        val referencedEnums = sortedSetOf<String>()
        fun collectEnumTypes(value: Any?) {
            when (value) {
                is JSONObject -> {
                    if (value.has("Enum")) {
                        value.optString("Enum").takeIf(String::isNotEmpty)?.let(referencedEnums::add)
                    }
                    val keys = value.keys()
                    while (keys.hasNext()) collectEnumTypes(value.opt(keys.next()))
                }
                is JSONArray -> for (index in 0 until value.length()) collectEnumTypes(value.opt(index))
            }
        }
        collectEnumTypes(type)
        val cases = JSONObject()
        for (name in referencedEnums) {
            cases.put(name, JSONArray(enumCases[name] ?: emptyList<String>()))
        }
        return JSONObject()
            .put("type", type ?: JSONObject.NULL)
            .put("enumCases", cases)
            .toString()
    }

    private fun buildFunctionRegistry(next: JSONObject): Pair<LinkedHashMap<String, JSONObject>, LinkedHashMap<String, JSONObject>> {
        val nextFunctions = next.optJSONArray("functions") ?: JSONArray()
        val installedFunctions = LinkedHashMap<String, JSONObject>(nextFunctions.length())
        for (index in 0 until nextFunctions.length()) {
            val function = nextFunctions.optJSONObject(index) ?: continue
            val name = function.optString("name").takeIf(String::isNotEmpty) ?: continue
            installedFunctions[name] = function
        }
        val components = next.optJSONArray("components") ?: JSONArray()
        for (index in 0 until components.length()) {
            val component = components.optJSONObject(index) ?: continue
            val methods = component.optJSONArray(NexaDevKeys.REF_METHODS) ?: continue
            for (methodIndex in 0 until methods.length()) {
                val method = methods.optJSONObject(methodIndex) ?: continue
                val name = method.optString("name").takeIf(String::isNotEmpty) ?: continue
                installedFunctions[name] = method
            }
        }
        val installedClassTypes = LinkedHashMap<String, JSONObject>()
        for (function in installedFunctions.values) {
            val classType = function.optJSONObject("receiver")?.optJSONObject("Class") ?: continue
            installedClassTypes[classType.optString("name")] = classType
        }
        return Pair(installedFunctions, installedClassTypes)
    }

    private fun invalidateExpressionPrograms() {
        expressionPrograms.clear()
        uncompiledExpressions.clear()
        functionPrograms.clear()
        uncompiledFunctions.clear()
    }

    fun install(
        next: JSONObject,
        identities: List<NexaDevStableIdentity>? = null,
        boundNodeKinds: IdentityHashMap<JSONObject, NexaDevNodeTag>? = null,
        boundExpressions: IdentityHashMap<JSONObject, NexaDevExpressionProgram>? = null,
        uncompiledExpressions: Set<JSONObject> = emptySet(),
    ) {
        val prep = prepareFullInstall(next)
        commitFullInstall(
            prep,
            null,
            identities ?: stableIdentities.orEmpty(),
            boundNodeKinds = boundNodeKinds,
            boundExpressions = boundExpressions,
            uncompiledExpressions = uncompiledExpressions,
        )
    }

    internal data class PreparedFullInstall(
        val next: JSONObject,
        val isHotReplacement: Boolean,
        val functions: Map<String, JSONObject>,
        val classTypes: Map<String, JSONObject>,
        val structs: Map<String, JSONArray>,
        val enumCases: Map<String, List<String>>,
        val moduleValues: Map<String, Any>,
        val moduleValueSignatures: Map<String, String>,
        val values: Map<String, Any>,
        val typeSignatures: Map<String, String>,
        val currentRoot: String?,
        val currentScreensSignature: String,
        val screens: JSONArray,
        val components: Map<String, JSONObject>,
    )

    private fun prepareFullInstall(next: JSONObject): PreparedFullInstall {
        val isHotReplacement = hasInstalledModule
        val screens = next.optJSONArray("screens") ?: JSONArray()
        val states = next.optJSONArray("states") ?: JSONArray()
        val (installedFunctions, installedClassTypes) = buildFunctionRegistry(next)
        val nextComponents = next.optJSONArray("components") ?: JSONArray()
        val componentsByName = LinkedHashMap<String, JSONObject>(nextComponents.length())
        for (index in 0 until nextComponents.length()) {
            val component = nextComponents.optJSONObject(index) ?: continue
            val name = component.optString("name").takeIf(String::isNotEmpty) ?: continue
            componentsByName[name] = component
        }
        val nextStructs = next.optJSONArray("structs") ?: JSONArray()
        val installedStructs = LinkedHashMap<String, JSONArray>(nextStructs.length())
        for (index in 0 until nextStructs.length()) {
            val declaration = nextStructs.optJSONObject(index) ?: continue
            val name = declaration.optString("name").takeIf(String::isNotEmpty) ?: continue
            installedStructs[name] = declaration.optJSONArray("fields") ?: JSONArray()
        }
        val nextEnums = next.optJSONArray("enums") ?: JSONArray()
        val installedEnumCases = LinkedHashMap<String, List<String>>(nextEnums.length())
        for (index in 0 until nextEnums.length()) {
            val declaration = nextEnums.optJSONObject(index) ?: continue
            val name = declaration.optString("name").takeIf(String::isNotEmpty) ?: continue
            val cases = declaration.optJSONArray("cases") ?: JSONArray()
            installedEnumCases[name] = (0 until cases.length()).map { cases.optString(it) }
        }
        val nextValues = mutableMapOf<String, Any>()
        val nextTypes = mutableMapOf<String, String>()
        val initialLocals = mutableMapOf<String, Any>()
        val nextModuleValues = mutableMapOf<String, Any>()
        val nextModuleSignatures = mutableMapOf<String, String>()
        val globals = next.optJSONArray("globals") ?: JSONArray()
        for (index in 0 until globals.length()) {
            val declaration = globals.optJSONObject(index) ?: continue
            val name = declaration.optString("name").takeIf(String::isNotEmpty) ?: continue
            val signature = stateShapeSignature(declaration.opt("ty"), installedEnumCases)
            nextModuleSignatures[name] = signature
            val retained = moduleValues[name].takeIf { moduleValueSignatures[name] == signature }
            val value = retained ?: if (declaration.has("initial")) {
                evaluate(declaration.get("initial"), initialLocals, "app")
            } else continue
            nextModuleValues[name] = value
            initialLocals[name] = value
            declaration.optJSONObject("ty")?.optJSONObject("Class")?.let { type ->
                installedClassTypes.putIfAbsent(type.optString("name"), type)
            }
        }
        fun installState(scope: String, declaration: JSONObject) {
            val name = declaration.optString("name")
            val identity = "$scope/state/$name"
            val typeSignature = stateShapeSignature(declaration.opt("ty"), installedEnumCases)
            nextTypes[identity] = typeSignature
            val previousType = typeSignatures[identity]
            val previousValue = values[identity]
            val resolvedValue = if (previousType == typeSignature && previousValue != null) {
                previousValue
            } else if (declaration.has("initial")) {
                evaluate(declaration.get("initial"), initialLocals, scope)
            } else {
                return
            }
            nextValues[identity] = resolvedValue
            initialLocals[name] = resolvedValue
        }
        for (index in 0 until states.length()) {
            states.optJSONObject(index)?.let { installState("app", it) }
        }
        for (screenIndex in 0 until screens.length()) {
            val screen = screens.optJSONObject(screenIndex) ?: continue
            val screenName = screen.optString("name").takeIf(String::isNotEmpty) ?: continue
            val screenStates = screen.optJSONArray("states") ?: JSONArray()
            for (stateIndex in 0 until screenStates.length()) {
                screenStates.optJSONObject(stateIndex)?.let { installState("screen/$screenName", it) }
            }
        }
        if (isHotReplacement) {
            val retainedValues = values.snapshot()
            for ((identity, value) in retainedValues) {
                if (!identity.startsWith("component/")) continue
                val separator = identity.lastIndexOf("/state/")
                if (separator < 0) continue
                val scope = identity.substring(0, separator)
                val stateName = identity.substring(separator + "/state/".length)
                val componentName = scope.removePrefix("component/").substringBefore('/')
                val component = componentsByName[componentName] ?: continue
                val componentStates = component.optJSONArray("states") ?: JSONArray()
                var declaration: JSONObject? = null
                for (stateIndex in 0 until componentStates.length()) {
                    val candidate = componentStates.optJSONObject(stateIndex) ?: continue
                    if (candidate.optString("name") == stateName) {
                        declaration = candidate
                        break
                    }
                }
                val signature = declaration?.let { stateShapeSignature(it.opt("ty"), installedEnumCases) } ?: continue
                if (typeSignatures[identity] != signature) continue
                nextValues[identity] = value
                nextTypes[identity] = signature
            }
            for ((identity, value) in retainedValues) {
                if (identity.startsWith("entry/") || identity.startsWith("navigator/")) {
                    val stateName = identity.substringAfter("/state/", "")
                    if (stateName.isEmpty()) continue
                    val screenName = identity.substringAfter("/screen/").substringBefore("/state/")
                    var declaration: JSONObject? = null
                    for (screenIndex in 0 until screens.length()) {
                        val screen = screens.optJSONObject(screenIndex) ?: continue
                        if (screen.optString("name") == screenName) {
                            val screenStates = screen.optJSONArray("states") ?: JSONArray()
                            for (stateIndex in 0 until screenStates.length()) {
                                val state = screenStates.optJSONObject(stateIndex) ?: continue
                                if (state.optString("name") == stateName) {
                                    declaration = state
                                    break
                                }
                            }
                            break
                        }
                    }
                    val signature = declaration?.let {
                        stateShapeSignature(it.opt("ty"), installedEnumCases)
                    } ?: continue
                    if (typeSignatures[identity] != signature) continue
                    nextValues[identity] = value
                    nextTypes[identity] = signature
                }
            }
        }
        val currentRoot = screens.optJSONObject(0)?.optString("name")
        val currentScreensSignature = (0 until screens.length()).joinToString(";") {
            screens.optJSONObject(it)?.optString("name").orEmpty()
        }
        return PreparedFullInstall(
            next = next,
            isHotReplacement = isHotReplacement,
            functions = installedFunctions,
            classTypes = installedClassTypes,
            structs = installedStructs,
            enumCases = installedEnumCases,
            moduleValues = nextModuleValues,
            moduleValueSignatures = nextModuleSignatures,
            values = nextValues,
            typeSignatures = nextTypes,
            currentRoot = currentRoot,
            currentScreensSignature = currentScreensSignature,
            screens = screens,
            components = componentsByName,
        )
    }

    private fun commitFullInstall(
        prep: PreparedFullInstall,
        translations: Map<String, Map<String, NexaDevValue>>?,
        identities: List<NexaDevStableIdentity>,
        nodeIndex: IdentityHashMap<JSONObject, String>? = null,
        boundNodeKinds: IdentityHashMap<JSONObject, NexaDevNodeTag>? = null,
        boundExpressions: IdentityHashMap<JSONObject, NexaDevExpressionProgram>? = null,
        uncompiledExpressions: Set<JSONObject> = emptySet(),
    ) {
        val preparedNodeIndex = nodeIndex ?: nodeIdentityIndex(prep.next, identities)
        if (preparedNodeIndex == null) {
            android.util.Log.w("NexaDevRuntime", "Could not resolve stable node paths; using positional identities")
        }
        invalidateExpressionPrograms()
        if (prep.isHotReplacement) {
            clearNativeTasks()
            animationSpecs.clear()
        }
        val indexedScreens = LinkedHashMap<String, JSONObject>(prep.screens.length())
        for (index in 0 until prep.screens.length()) {
            val screen = prep.screens.optJSONObject(index) ?: continue
            val name = screen.optString("name").takeIf(String::isNotEmpty) ?: continue
            indexedScreens[name] = screen
        }
        functions = prep.functions.toMutableMap()
        functionRevisions.keys.retainAll(prep.functions.keys)
        for (name in prep.functions.keys) {
            val revision = functionRevisions.getOrPut(name) { mutableIntStateOf(0) }
            revision.intValue++
        }
        classTypes = prep.classTypes.toMutableMap()
        structs = prep.structs.toMutableMap()
        enumCases = prep.enumCases.toMutableMap()
        moduleValues = prep.moduleValues.toMutableMap()
        moduleValueSignatures = prep.moduleValueSignatures.toMutableMap()
        values.clear()
        values.putAll(prep.values)
        typeSignatures = prep.typeSignatures.toMutableMap()
        if (prep.isHotReplacement) {
            val currentScreens = mutableSetOf<String>()
            for (screenIndex in 0 until prep.screens.length()) {
                val screen = prep.screens.optJSONObject(screenIndex) ?: continue
                currentScreens += screen.optString("name")
            }
            activeScreenParameters.keys.removeAll { it.substringAfterLast('/') !in currentScreens }
        }
        val currentRoot = prep.currentRoot
        val currentScreensSignature = prep.currentScreensSignature
        if (navigationRoot != currentRoot) {
            navigationRoot = currentRoot
            navigationScreensSignature = currentScreensSignature
            navigationEpoch++
        } else {
            navigationScreensSignature = currentScreensSignature
        }
        if (translations != null) {
            hotTranslations = translations
        }
        currentModule = prep.next
        module = prep.next
        screenDeclarationsByName = indexedScreens
        componentDeclarationsByName = prep.components.toMutableMap()
        nodeKinds.clear()
        if (boundNodeKinds == null) bindNodeKinds(prep.next) else nodeKinds.putAll(boundNodeKinds)
        boundExpressions?.let(expressionPrograms::putAll)
        this.uncompiledExpressions.addAll(uncompiledExpressions)
        stableIdentities = identities
        nodeIdentityByObject = preparedNodeIndex ?: IdentityHashMap()
        if (prep.isHotReplacement) refreshNativeEventSubscriptions(prep.next)
        screenOverrides.clear()
        moduleRevision++
        moduleGeneration++
        diagnostics = emptyList()
        if (!hasInstalledModule) {
            hasInstalledModule = true
            appLifecycleEpoch++
        }
    }

    fun clearScope(scope: String) {
        activeScreenParameters.remove(scope)
        clearNativeTasks(scope)
        clearNativeEventSubscriptions(scope)
        val statePrefix = "$scope/"
        val keysToRemove = values.keys.filter { it.startsWith(statePrefix) }
        for (key in keysToRemove) {
            values.remove(key)
            typeSignatures.remove(key)
        }
        stateCommandRevisions.keys.removeAll { it.startsWith(statePrefix) }
    }

    fun hotRestart() {
        presentedRoutes.clear()
        clearNativeTasks()
        clearNativeEventSubscriptions()
        animationSpecs.clear()
        activeScreenParameters.clear()
        stateCommandRevisions.clear()
        val current = currentModule ?: module ?: return
        val states = current.optJSONArray("states") ?: JSONArray()
        val screens = current.optJSONArray("screens") ?: JSONArray()
        values.clear()
        val initialLocals = mutableMapOf<String, Any>()
        for (index in 0 until states.length()) {
            val state = states.optJSONObject(index) ?: continue
            val name = state.optString("name")
            if (state.has("initial")) {
                val value = evaluate(state.get("initial"), initialLocals, "app")
                values["app/state/$name"] = value
                initialLocals[name] = value
            }
        }
        for (screenIndex in 0 until screens.length()) {
            val screen = screens.optJSONObject(screenIndex) ?: continue
            val screenName = screen.optString("name").takeIf(String::isNotEmpty) ?: continue
            val screenStates = screen.optJSONArray("states") ?: JSONArray()
            for (stateIndex in 0 until screenStates.length()) {
                val state = screenStates.optJSONObject(stateIndex) ?: continue
                val name = state.optString("name")
                if (state.has("initial")) {
                    val value = evaluate(state.get("initial"), initialLocals, "screen/$screenName")
                    values["screen/$screenName/state/$name"] = value
                    initialLocals[name] = value
                }
            }
        }
        navigationEpoch++
        moduleRevision++
        moduleGeneration++
        appLifecycleEpoch++
    }

    /**
     * The currently installed module, frozen after publication.
     *
     * Patch preparation reads this snapshot on the WebSocket worker. Every
     * publish installs a new object and never mutates a previous one, so a
     * worker can safely read the reference it captured.
     */
    fun snapshotModule(): JSONObject? = currentModule ?: module

    internal class PreparedPatchIdentities(
        val records: List<NexaDevStableIdentity>,
        val replacementIndex: IdentityHashMap<JSONObject, String>?,
    )

    fun preparePatchIdentities(
        prepared: NexaDevPreparedPatch,
        identities: List<NexaDevStableIdentity>?,
    ): PreparedPatchIdentities? {
        val records = identities ?: stableIdentities.orEmpty()
        if (identities == null && (prepared.functionBodiesOnly || prepared.changeCount == 0)) {
            return PreparedPatchIdentities(records, replacementIndex = null)
        }
        if (prepared.screenNames != null) {
            val replacement = nodeIdentityIndexForScreens(prepared.candidate, records, prepared.screenNames)
                ?: return null
            return PreparedPatchIdentities(records, replacement)
        }
        val replacement = nodeIdentityIndex(prepared.candidate, records) ?: return null
        return PreparedPatchIdentities(records, replacement)
    }

    /** Reindex only replaced screen bodies; object identities in other screens remain mounted. */
    private fun nodeIdentityIndexForScreens(
        module: JSONObject,
        identities: List<NexaDevStableIdentity>,
        screenNames: Set<String>,
    ): IdentityHashMap<JSONObject, String>? {
        val screens = module.optJSONArray("screens") ?: return null
        val changedIndexes = HashMap<Int, String>(screenNames.size)
        for (index in 0 until screens.length()) {
            val screen = screens.optJSONObject(index) ?: return null
            val name = screen.optString("name")
            if (name in screenNames) changedIndexes[index] = name
        }
        if (changedIndexes.size != screenNames.size) return null

        val result = IdentityHashMap<JSONObject, String>(nodeIdentityByObject)
        val prefixes = screenNames.mapTo(HashSet()) { "screen/${escapeIdentitySegment(it)}/" }
        val iterator = result.entries.iterator()
        while (iterator.hasNext()) {
            val entry = iterator.next()
            if (prefixes.any { prefix -> entry.value.startsWith(prefix) }) iterator.remove()
        }

        var expectedCount = 0
        for (identity in identities) {
            if (identity.kind != NexaDevIdentityKind.Node) continue
            val stableId = identity.id
            if (prefixes.none { prefix -> stableId.startsWith(prefix) }) continue
            val path = identity.path ?: return null
            if (path.size < 2 || path[0] != "screens") return null
            val screenIndex = path[1].toIntOrNull() ?: return null
            if (screenIndex !in changedIndexes) return null
            var value: Any? = module
            for (segment in path) {
                value = when (val current = value) {
                    is JSONObject -> current.opt(segment).takeUnless { it === JSONObject.NULL }
                    is JSONArray -> segment.toIntOrNull()?.let { current.opt(it) }
                    else -> null
                } ?: return null
            }
            result[value as? JSONObject ?: return null] = stableId
            expectedCount++
        }
        val indexedChangedCount = result.values.count { stableId -> prefixes.any { stableId.startsWith(it) } }
        return result.takeIf { indexedChangedCount == expectedCount }
    }

    private fun escapeIdentitySegment(value: String): String =
        value.replace("%", "%25").replace("/", "%2F")

    /**
     * Commits one prepared candidate and its translations on the UI thread.
     *
     * The commit is rejected without changing anything when another revision
     * was installed while the candidate was prepared, when the candidate does
     * not match the snapshot it was prepared from, or when partial state
     * installation cannot complete. Callers acknowledge only `true`.
     */
    fun commitPreparedPatch(
        prepared: NexaDevPreparedPatch,
        resourceReplacements: List<NexaDevResourceReplacement>,
        resourceRemovals: List<NexaDevResourceId>,
        identities: PreparedPatchIdentities,
    ): Boolean {
        check(Looper.myLooper() == Looper.getMainLooper()) {
            "Nexa DevRuntime module commits must run on the main thread"
        }
        val installed = currentModule ?: module ?: return false
        if (installed !== prepared.baseModule) return false
        val candidate = prepared.candidate
        val nextIdentities = identities.records
        val nextNodeIdentityIndex = identities.replacementIndex ?: nodeIdentityByObject

        val needsStateReconciliation = prepared.changeCount > 0 && !prepared.functionBodiesOnly
        val prevFunctions = functions
        val prevClassTypes = classTypes
        val prevValuesSnapshot = if (needsStateReconciliation) values.snapshot() else null
        val prevTypeSignaturesSnapshot = if (needsStateReconciliation) HashMap(typeSignatures) else null
        val prevCurrentModule = currentModule
        val prevModule = module
        var screenPublication: PatchedScreenPublication? = null

        val committed = try {
            val ok = when {
                prepared.functionBodiesOnly -> installPatchedFunctions(prepared)
                prepared.changeCount == 0 -> true
                prepared.screenNames != null -> {
                    screenPublication = installPatchedScreens(prepared)
                    screenPublication != null
                }
                else -> {
                    val fullPrep = prepareFullInstall(candidate)
                    commitFullInstall(
                        fullPrep,
                        null,
                        nextIdentities,
                        nextNodeIdentityIndex,
                        prepared.boundNodeKinds,
                        prepared.boundScreenExpressions,
                        prepared.uncompiledScreenExpressions,
                    )
                    applyResourceDelta(resourceReplacements, resourceRemovals)
                    return true
                }
            }
            if (ok) applyResourceDelta(resourceReplacements, resourceRemovals)
            ok
        } catch (error: Exception) {
            android.util.Log.e("NexaDevRuntime", "Rejected Dev IR patch during installation, rolled back", error)
            false
        }
        if (!committed) {
            functions = prevFunctions
            classTypes = prevClassTypes
            currentModule = prevCurrentModule
            module = prevModule
            if (prevValuesSnapshot != null && prevTypeSignaturesSnapshot != null) {
                values.clear()
                values.putAll(prevValuesSnapshot)
                typeSignatures.clear()
                typeSignatures.putAll(prevTypeSignaturesSnapshot)
            }
            return false
        }

        screenPublication?.let { publication ->
            for ((name, change) in publication.changes) {
                invalidateExpressionPrograms(change.previous)
                publication.screens.put(change.index, change.replacement)
                screenOverrides[name] = change.replacement
                screenDeclarationsByName[name] = change.replacement
            }
            nodeKinds.putAll(prepared.boundNodeKinds)
            expressionPrograms.putAll(prepared.boundScreenExpressions)
            uncompiledExpressions.addAll(prepared.uncompiledScreenExpressions)
        }

        if (!prepared.functionBodiesOnly && prepared.screenNames == null) {
            expressionPrograms.clear()
            uncompiledExpressions.clear()
        }
        if (prepared.changeCount > 0) currentModule = candidate
        // Function bodies invalidate only their mounted callers through
        // functionRevisions. A screen declaration replacement is observed by
        // that screen's navigation content through screenOverrides. Publishing
        // the whole module for either update would recompose every screen.
        if (prepared.changeCount > 0 && !prepared.functionBodiesOnly && prepared.screenNames == null) {
            module = candidate
        }
        stableIdentities = nextIdentities
        nodeIdentityByObject = nextNodeIdentityIndex
        diagnostics = emptyList()
        if (!prepared.functionBodiesOnly && prepared.screenNames == null) {
            moduleRevision += 1
            moduleGeneration += 1
        }
        android.util.Log.i(
            "NexaDevRuntime",
            "Committed typed delta changes=${prepared.changeCount} functionBodies=${prepared.functionBodiesOnly}",
        )
        return true
    }

    /** Update only changed function entries for body-only hot reloads. */
    private fun installPatchedFunctions(prepared: NexaDevPreparedPatch): Boolean {
        val names = prepared.functionNames ?: return false
        val replacements = prepared.changedFunctions
        if (replacements.keys != names || replacements.any { (name, declaration) ->
                name.isEmpty() || declaration.optString("name") != name || !functions.containsKey(name)
            }
        ) return false
        val previousFunctions = HashMap<String, JSONObject>(names.size)
        for (name in names) previousFunctions[name] = functions[name] ?: return false
        functions = HashMap(functions).apply { putAll(replacements) }
        for (name in replacements.keys) {
            invalidateExpressionPrograms(previousFunctions.getValue(name))
            val program = prepared.boundFunctions[name]
            if (program != null) {
                functionPrograms[name] = program
                uncompiledFunctions.remove(name)
            } else {
                functionPrograms.remove(name)
                uncompiledFunctions.add(name)
            }
            functionRevisions[name]?.let { it.intValue++ }
        }
        return true
    }

    private data class PatchedScreenChange(
        val index: Int,
        val previous: JSONObject,
        val replacement: JSONObject,
    )

    private data class PatchedScreenPublication(
        val screens: JSONArray,
        val changes: Map<String, PatchedScreenChange>,
    )

    private fun installPatchedScreens(prepared: NexaDevPreparedPatch): PatchedScreenPublication? {
        val screenNames = prepared.screenNames ?: return null
        val declarations = prepared.changedScreens
        if (declarations.keys != screenNames) return null
        val plan = buildPatchedScreensPlan(declarations) ?: return null
        val publishedModule = module ?: return null
        val publishedScreens = publishedModule.optJSONArray("screens") ?: return null
        val screenIndexes = HashMap<String, Int>(screenNames.size)
        for (index in 0 until publishedScreens.length()) {
            val screen = publishedScreens.optJSONObject(index) ?: return null
            val name = screen.optString("name").takeIf(String::isNotEmpty) ?: return null
            if (name in screenNames && screenIndexes.put(name, index) != null) return null
        }
        if (screenIndexes.keys != screenNames) return null
        val changes = HashMap<String, PatchedScreenChange>(screenNames.size)
        for (name in screenNames) {
            val index = screenIndexes.getValue(name)
            val previous = publishedScreens.optJSONObject(index) ?: return null
            changes[name] = PatchedScreenChange(index, previous, declarations.getValue(name))
        }
        for (key in plan.obsoleteStateKeys) {
            values.remove(key)
            typeSignatures.remove(key)
        }
        for ((key, signature) in plan.pendingTypes) typeSignatures[key] = signature
        for ((key, value) in plan.pendingValues) values[key] = value
        return PatchedScreenPublication(publishedScreens, changes)
    }

    /** Drop cached operands and tags owned by a replaced declaration. */
    private fun invalidateExpressionPrograms(declaration: JSONObject) {
        val pending = ArrayDeque<Any>()
        val visited = java.util.Collections.newSetFromMap(IdentityHashMap<Any, Boolean>())
        pending.add(declaration)
        while (pending.isNotEmpty()) {
            when (val value = pending.removeLast()) {
                is JSONObject -> {
                    if (!visited.add(value)) continue
                    nodeKinds.remove(value)
                    expressionPrograms.remove(value)
                    uncompiledExpressions.remove(value)
                    val keys = value.keys()
                    while (keys.hasNext()) value.opt(keys.next())?.let(pending::add)
                }
                is JSONArray -> {
                    if (!visited.add(value)) continue
                    for (index in 0 until value.length()) value.opt(index)?.let(pending::add)
                }
            }
        }
    }

    /** Bind typed node tags once for full installs and native rebuild deltas. */
    private fun bindNodeKinds(module: JSONObject) {
        val pending = ArrayDeque<Any>()
        val visited = java.util.Collections.newSetFromMap(IdentityHashMap<Any, Boolean>())
        pending.add(module)
        while (pending.isNotEmpty()) {
            when (val value = pending.removeLast()) {
                is JSONObject -> {
                    if (!visited.add(value)) continue
                    if (value.length() == 1) {
                        val keys = value.keys()
                        if (keys.hasNext()) NexaDevNodeTag.decode(keys.next())?.let { nodeKinds[value] = it }
                    }
                    val keys = value.keys()
                    while (keys.hasNext()) value.opt(keys.next())?.let(pending::add)
                }
                is JSONArray -> {
                    if (!visited.add(value)) continue
                    for (index in 0 until value.length()) value.opt(index)?.let(pending::add)
                }
            }
        }
    }

    private data class PatchedScreensPlan(
        val obsoleteStateKeys: Set<String>,
        val pendingTypes: Map<String, String>,
        val pendingValues: Map<String, Any>,
    )

    private fun buildPatchedScreensPlan(
        screenDeclarations: Map<String, JSONObject>,
    ): PatchedScreensPlan? {
        val pendingValues = mutableMapOf<String, Any>()
        val pendingTypes = mutableMapOf<String, String>()
        val obsolete = mutableSetOf<String>()
        for ((screenName, screen) in screenDeclarations) {
            if (screenName.isEmpty() || screen.optString("name") != screenName) return null
            val scope = "screen/$screenName"
            val screenStates = screen.optJSONArray("states") ?: JSONArray()
            val currentScreenKeys = mutableSetOf<String>()
            for (stateIndex in 0 until screenStates.length()) {
                val declaration = screenStates.optJSONObject(stateIndex) ?: return null
                val name = declaration.optString("name")
                val identity = "$scope/state/$name"
                currentScreenKeys.add(identity)
                val typeSignature = stateShapeSignature(declaration.opt("ty"), enumCases)
                val previousType = typeSignatures[identity]
                val previousValue = values[identity]
                if (previousType != typeSignature || previousValue == null) {
                    if (!declaration.has("initial")) return null
                    pendingTypes[identity] = typeSignature
                    pendingValues[identity] = evaluate(declaration.get("initial"), emptyMap(), scope)
                }
            }
            obsolete.addAll(values.keys.filter { it.startsWith("$scope/state/") && it !in currentScreenKeys })
        }
        return PatchedScreensPlan(obsolete, pendingTypes, pendingValues)
    }

    fun publishDiagnostics(next: List<NexaDevDiagnostic>) {
        diagnostics = next
    }

    fun reportRuntimeFailure(error: Throwable) {
        val located = error as? NexaDevLocatedRuntimeException
        val pluginFailure = error as? NexaDevPluginFailure
        val diagnostic = NexaDevDiagnostic(
            file = located?.sourceFile ?: pluginFailure?.sourceFile ?: "<runtime>",
            line = located?.line ?: pluginFailure?.sourceLine ?: 1,
            column = located?.column ?: pluginFailure?.sourceColumn ?: 1,
            message = located?.cause?.message?.takeIf(String::isNotBlank)
                ?: error.message?.takeIf(String::isNotBlank)
                ?: error.javaClass.simpleName,
            stackTrace = error.stackTraceToString(),
        )
        if (Looper.myLooper() == Looper.getMainLooper()) {
            diagnostics = listOf(diagnostic)
        } else {
            mainHandler.post { diagnostics = listOf(diagnostic) }
        }
    }

    fun requestEditorOpen(diagnostic: NexaDevDiagnostic) {
        openEditorHandler?.invoke(diagnostic)
    }

    private fun stateStorageKey(name: String, scope: String): String {
        val scopedKey = "$scope/state/$name"
        return nexaDevStateStorageKey(name, scope, values.containsKey(scopedKey))
    }

    fun state(name: String, scope: String = "app"): Any =
        values[stateStorageKey(name, scope)] ?: moduleValues[name] ?: JSONObject.NULL

    internal fun evaluateProgramState(
        name: String,
        animated: Boolean,
        locals: Map<String, Any>,
        scope: String,
    ): Any {
        if (animated) locals["__nexa_presented_animated:$name"]?.let { return it }
        return locals[name] ?: moduleValues[name] ?: state(name, scope)
    }

    internal fun evaluateProgramLocated(
        fields: JSONObject,
        expression: NexaDevExpressionProgram,
        locals: Map<String, Any>,
        scope: String,
    ): Any {
        return try {
            expression.evaluate(this, locals, scope).also {
                attachPendingPluginFailureLocation(fields, pendingPluginFailure)
            }
        } catch (error: Throwable) {
            throw locateExpressionFailure(fields, error)
        }
    }

    internal fun evaluateProgramMember(base: Any, name: String, optional: Boolean): Any {
        if (optional && (base == JSONObject.NULL)) return JSONObject.NULL
        return when (base) {
            is NexaDevUserClassInstance -> base.fields[name] ?: JSONObject.NULL
            is NexaDevDynamicRow -> base.fields[name] ?: JSONObject.NULL
            is Map<*, *> -> base[name] ?: JSONObject.NULL
            else -> JSONObject.NULL
        }
    }

    internal fun evaluateProgramArithmetic(operation: String, left: Any, right: Any, type: String): Any =
        arithmetic(operation, left, right, type)

    private fun programFunction(name: String): NexaDevFunctionProgram? {
        observeFunction(name)
        functionPrograms[name]?.let { return it }
        if (name in uncompiledFunctions) return null
        val program = functions[name]?.let(NexaDevFunctionProgram::compile)
        if (program == null) {
            uncompiledFunctions.add(name)
            return null
        }
        functionPrograms.putIfAbsent(name, program)
        return functionPrograms[name]
    }

    private fun observeFunction(name: String) {
        // Reading the revision subscribes the calling composition scope to
        // this declaration, even when its executable program was cached.
        functionRevisions[name]?.intValue
    }

    internal fun invokeProgramFunction0(
        name: String,
        rawCall: NexaDevValue.ObjectValue,
        locals: Map<String, Any>,
        scope: String,
    ): Any {
        val program = programFunction(name)
        if (program == null) return invokeFunction(rawCall.toWireValue() as JSONObject, locals, scope)
        if (program.parameters.isNotEmpty() || !activeFunctions.add(name)) return JSONObject.NULL
        return try {
            program.invoke0(this, locals, scope)
        } finally {
            activeFunctions.remove(name)
        }
    }

    internal fun invokeProgramFunction1(
        name: String,
        argument: Any,
        rawCall: NexaDevValue.ObjectValue,
        locals: Map<String, Any>,
        scope: String,
    ): Any {
        val program = programFunction(name)
        if (program == null) return invokeFunction(rawCall.toWireValue() as JSONObject, locals, scope)
        if (program.parameters.size != 1 || !activeFunctions.add(name)) return JSONObject.NULL
        return try {
            program.invoke1(this, argument, locals, scope)
        } finally {
            activeFunctions.remove(name)
        }
    }

    internal fun invokeProgramFunction(
        name: String,
        arguments: Array<Any>,
        rawCall: NexaDevValue.ObjectValue,
        locals: Map<String, Any>,
        scope: String,
    ): Any {
        val program = programFunction(name)
        if (program == null) return invokeFunction(rawCall.toWireValue() as JSONObject, locals, scope)
        if (arguments.size != program.parameters.size || !activeFunctions.add(name)) return JSONObject.NULL
        return try {
            program.invoke(this, arguments, locals, scope)
        } finally {
            activeFunctions.remove(name)
        }
    }

    fun stateCommandRevision(name: String, scope: String = "app"): Int =
        stateCommandRevisions[stateStorageKey(name, scope)] ?: 0

    fun setState(name: String, value: Any, scope: String = "app") {
        val target = stateStorageKey(name, scope)
        if (values[target] == value) return
        stateCommandRevisions[target] = (stateCommandRevisions[target] ?: 0) + 1
        runtimeTrace("state_update ${runtimeTraceScope(scope)}:$name")
        values[target] = value
    }

    fun setScrollPositionFromNative(
        name: String,
        value: Int,
        scope: String = "app",
        expectedCommandRevision: Int,
    ) {
        val target = stateStorageKey(name, scope)
        if ((stateCommandRevisions[target] ?: 0) != expectedCommandRevision) return
        if ((values[target] as? Number)?.toInt() == value) return
        values[target] = value
    }

    internal fun runtimeTrace(event: String) {
        if (runtimeTraceEnabled) android.util.Log.i("Nexa", "[TRACE] $event")
    }

    internal fun runtimeTraceScope(scope: String): String = when {
        scope == "app" -> "app"
        scope.startsWith("screen/") -> "screen"
        scope.startsWith("component/") -> "component"
        else -> "other"
    }

    fun setAnimationSpec(name: String, raw: Any?, scope: String) {
        animationSpecs[animationStateKey(name, scope)] = devAnimationSpec(raw)
    }

    fun animationSpec(name: String, scope: String): androidx.compose.animation.core.AnimationSpec<Float> =
        animationSpecs[animationStateKey(name, scope)] ?: androidx.compose.animation.core.snap()

    fun clearAnimationSpec(name: String, scope: String) {
        animationSpecs.remove(animationStateKey(name, scope))
    }

    private fun animationStateKey(name: String, scope: String): String =
        if (values.containsKey("$scope/state/$name") || !scope.startsWith("screen/")) {
            "$scope/state/$name"
        } else {
            "app/state/$name"
        }

    internal fun <T> devAnimationSpec(raw: Any?): androidx.compose.animation.core.FiniteAnimationSpec<T> {
        val tagged = raw as? JSONObject
        val kind = raw as? String
            ?: tagged?.keys()?.asSequence()?.firstOrNull()
            ?: return androidx.compose.animation.core.spring()
        val fields = tagged?.optJSONObject(kind) ?: JSONObject()
        return when (kind) {
            "Spring" -> {
                val response = fields.optDouble("response", 0.5).coerceAtLeast(0.0001)
                val damping = fields.optDouble("damping", 0.825).toFloat().coerceAtLeast(0.0001f)
                val stiffness = (100.0 / (response * response)).toFloat()
                androidx.compose.animation.core.spring(dampingRatio = damping, stiffness = stiffness)
            }
            "Tween" -> {
                val durationMillis = (fields.optDouble("duration", 0.3) * 1000.0)
                    .coerceIn(1.0, 60_000.0)
                    .roundToInt()
                val delayMillis = (fields.optDouble("delay", 0.0) * 1000.0)
                    .coerceIn(0.0, 60_000.0)
                    .roundToInt()
                val easingValue = fields.opt("easing")
                val easing = when (easingValue) {
                    null, JSONObject.NULL -> androidx.compose.animation.core.FastOutSlowInEasing
                    is JSONObject -> {
                        val bezier = easingValue.optJSONObject("CubicBezier") ?: JSONObject()
                        androidx.compose.animation.core.CubicBezierEasing(
                            bezier.optDouble("x1").toFloat(),
                            bezier.optDouble("y1").toFloat(),
                            bezier.optDouble("x2").toFloat(),
                            bezier.optDouble("y2").toFloat(),
                        )
                    }
                    else -> when (easingValue as? String ?: "EaseInOut") {
                    "Linear" -> androidx.compose.animation.core.LinearEasing
                    "EaseIn" -> androidx.compose.animation.core.FastOutLinearInEasing
                    "EaseOut" -> androidx.compose.animation.core.LinearOutSlowInEasing
                    else -> androidx.compose.animation.core.FastOutSlowInEasing
                    }
                }
                androidx.compose.animation.core.tween(durationMillis = durationMillis, delayMillis = delayMillis, easing = easing)
            }
            "EaseIn" -> androidx.compose.animation.core.tween(durationMillis = 300, easing = androidx.compose.animation.core.FastOutLinearInEasing)
            "EaseOut" -> androidx.compose.animation.core.tween(durationMillis = 300, easing = androidx.compose.animation.core.LinearOutSlowInEasing)
            "EaseInOut" -> androidx.compose.animation.core.tween(durationMillis = 300, easing = androidx.compose.animation.core.FastOutSlowInEasing)
            "Linear" -> androidx.compose.animation.core.tween(durationMillis = 300, easing = androidx.compose.animation.core.LinearEasing)
            else -> androidx.compose.animation.core.spring()
        }
    }

    fun locals(scope: String, parameters: Map<String, Any>): Map<String, Any> {
        return parameters
    }

    fun bindings(
        declarations: JSONArray?,
        parameters: Map<String, Any>,
        scope: String,
    ): Map<String, Any> {
        val resolved = parameters.toMutableMap()
        if (declarations == null) return resolved
        for (index in 0 until declarations.length()) {
            val declaration = declarations.optJSONObject(index) ?: continue
            val name = declaration.optString("name").takeIf(String::isNotEmpty) ?: continue
            val initial = declaration.opt("initial") ?: continue
            val type = declaration.optJSONObject("ty")
            val stableNativeValue = type?.has("Class") == true ||
                type?.has("Plugin") == true ||
                type?.has("Signal") == true
            if (declaration.optBoolean("mutable") || stableNativeValue) {
                val identity = "$scope/state/$name"
                typeSignatures[identity] = stateShapeSignature(declaration.opt("ty"), enumCases)
                if (!values.containsKey(identity)) {
                    values[identity] = evaluate(initial, resolved, scope)
                }
                // Mutable state must be read through `state(name, scope)` so
                // callback closures do not keep the value captured when their
                // containing screen was first rendered. Immutable native
                // values still need a local binding for member access.
                if (!declaration.optBoolean("mutable")) {
                    resolved[name] = values[identity] ?: JSONObject.NULL
                }
            } else {
                resolved[name] = evaluate(initial, resolved, scope)
            }
        }
        return resolved
    }

    fun evaluate(raw: Any?, locals: Map<String, Any>, scope: String = "app"): Any {
        // Compiled expressions and function frames retain thread-confined
        // scratch buffers. Background tasks keep the stateless compatibility
        // evaluator; UI expressions use the retained hot-path programs.
        if (Looper.myLooper() != Looper.getMainLooper()) {
            return evaluateLegacy(raw, locals, scope)
        }
        val expression = raw as? JSONObject
        if (expression != null) expressionProgram(expression)?.let { return it.evaluate(this, locals, scope) }
        return evaluateLegacy(raw, locals, scope)
    }

    internal fun expressionProgram(expression: JSONObject): NexaDevExpressionProgram? {
        if (uncompiledExpressions.contains(expression)) return null
        expressionPrograms[expression]?.let { return it }
        val program = compileNexaDevExpression(expression)
        if (program == null) {
            uncompiledExpressions.add(expression)
            return null
        }
        val installed = expressionPrograms.putIfAbsent(expression, program)
        return installed ?: program
    }

    internal fun evaluateLegacy(raw: Any?, locals: Map<String, Any>, scope: String = "app"): Any {
        val expression = when (raw) {
            is JSONObject -> raw
            is String -> return when (raw) {
                NexaDevExprKind.SCREEN_WIDTH -> locals["__nexa_screen_width"] ?: 0.0
                NexaDevExprKind.SCREEN_HEIGHT -> locals["__nexa_screen_height"] ?: 0.0
                NexaDevExprKind.IS_REGULAR_WIDTH, NexaDevExprKind.IS_REGULAR_HEIGHT -> true
                NexaDevExprKind.IS_COMPACT_WIDTH, NexaDevExprKind.IS_COMPACT_HEIGHT -> false
                NexaDevExprKind.NAVIGATION_CAN_GO_BACK -> {
                    val nav = resolveNavController(locals = locals, scope = scope)
                    nav?.previousBackStackEntry != null
                }
                else -> raw
            }
            else -> return raw ?: JSONObject.NULL
        }
        val iterator = expression.keys()
        if (!iterator.hasNext()) return JSONObject.NULL
        val kind = iterator.next()
        val payload = expression.opt(kind)
        return when (kind) {
            NexaDevExprKind.ICON -> expression
            NexaDevExprKind.NAVIGATION_PUSH_FOR_RESULT -> JSONObject.NULL
            NexaDevExprKind.ICON_WITH -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val copy = JSONObject(fields.toString())
                if (fields.has("base")) {
                    copy.put("base", evaluate(fields.opt("base"), locals, scope))
                }
                JSONObject().put(NexaDevExprKind.ICON_WITH, copy)
            }
            NexaDevExprKind.SYSTEM_INSET -> when (payload as? String) {
                "Top" -> locals["__nexa_system_inset_top"] ?: 0.0
                "Bottom" -> locals["__nexa_system_inset_bottom"] ?: 0.0
                "Leading" -> locals["__nexa_system_inset_leading"] ?: 0.0
                "Trailing" -> locals["__nexa_system_inset_trailing"] ?: 0.0
                else -> 0.0
            }
            NexaDevExprKind.COMPONENT_REF_CREATE -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val namespace = fields.optString("namespace", "Nexa")
                val name = fields.optString("name")
                val identity = fields.optString("identity")
                val key = "$scope/component-ref/$namespace.$name/$identity"
                componentRefs[key] ?: run {
                    val reference: Any? = if (namespace == "Nexa" && name == "BottomSheet") {
                        NexaBottomSheetRef()
                    } else if (namespace == "Nexa" && name == "FastList") {
                        NexaFastListRef()
                    } else if (namespace == "Nexa" && name == "ScrollView") {
                        NexaScrollViewRef()
                    } else if (namespace == "Nexa" && name == "TextInput") {
                        NexaTextInputRef()
                    } else if (namespace == "Nexa") {
                        NexaDevComponentRef(name, key)
                    } else {
                        NexaDevPluginBridge.constructComponentRef(namespace, name)
                    }
                    reference?.also { componentRefs[key] = it } ?: JSONObject.NULL
                }
            }
            NexaDevExprKind.STRING -> payload as? String ?: ""
            NexaDevExprKind.ADAPTIVE_COLOR -> {
                val fields = payload as? JSONObject ?: JSONObject()
                NexaDevAdaptiveColor(
                    light = fields.optJSONObject("light") ?: JSONObject(),
                    dark = fields.optJSONObject("dark") ?: JSONObject(),
                )
            }
            NexaDevExprKind.LOCALIZED_TEXT -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val key = fields.optString("key")
                val source = fields.opt("value")
                val fallback = if (source == null || source === JSONObject.NULL) key else localizedInterpolationText(source, locals, scope)
                localizedText(key, fallback, source, locals, scope)
            }
            NexaDevExprKind.BOOL -> payload as? Boolean ?: false
            NexaDevExprKind.NUMBER -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val rawValue = fields.optString("raw", payload?.toString() ?: "0")
                when (fields.optString("ty")) {
                    "Int8" -> rawValue.toByteOrNull() ?: 0
                    "Int16" -> rawValue.toShortOrNull() ?: 0
                    "Int32" -> rawValue.toIntOrNull() ?: 0
                    "Int64" -> rawValue.toLongOrNull() ?: 0L
                    "UInt8" -> rawValue.toUByteOrNull() ?: 0u.toUByte()
                    "UInt16" -> rawValue.toUShortOrNull() ?: 0u.toUShort()
                    "UInt32" -> rawValue.toUIntOrNull() ?: 0u
                    "UInt64" -> rawValue.toULongOrNull() ?: 0uL
                    "Float32" -> rawValue.toFloatOrNull() ?: 0f
                    "Float64" -> rawValue.toDoubleOrNull() ?: 0.0
                    else -> if (rawValue.contains('.')) rawValue.toDoubleOrNull() ?: 0.0 else rawValue.toLongOrNull() ?: 0L
                }
            }
            NexaDevExprKind.ENUM_VALUE, NexaDevExprKind.PLUGIN_ENUM_VALUE -> (payload as? JSONObject)?.optString("case_name") ?: ""
            NexaDevExprKind.PLUGIN_ENUM_CONSTRUCTOR -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val rawArguments = fields.optJSONArray("arguments") ?: JSONArray()
                val arguments = (0 until rawArguments.length()).map { evaluate(rawArguments.opt(it), locals, scope) }
                mapOf(
                    "__nexaEnum" to "${fields.optString("namespace")}.${fields.optString("enum_name")}",
                    "case_name" to fields.optString("case_name"),
                    "arguments" to arguments,
                )
            }
            NexaDevExprKind.PLUGIN_ENUM_OPTIONAL_CONSTRUCTOR -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val value = evaluate(fields.opt("value"), locals, scope)
                val isNull = value === JSONObject.NULL
                mapOf(
                    "__nexaEnum" to "${fields.optString("namespace")}.${fields.optString("enum_name")}",
                    "case_name" to fields.optString(if (isNull) "null_case_name" else "case_name"),
                    "arguments" to if (isNull) emptyList<Any>() else listOf(value),
                )
            }
            NexaDevExprKind.ARRAY -> {
                val array = payload as? JSONArray ?: JSONArray()
                (0 until array.length()).map { evaluate(array.opt(it), locals, scope) }
            }
            NexaDevExprKind.SET -> {
                val array = payload as? JSONArray ?: JSONArray()
                (0 until array.length()).map { evaluate(array.opt(it), locals, scope) }.toSet()
            }
            NexaDevExprKind.MAP -> {
                val array = payload as? JSONArray ?: JSONArray()
                val result = mutableMapOf<String, Any>()
                for (index in 0 until array.length()) {
                    val pair = array.optJSONArray(index) ?: continue
                    val key = stringify(evaluate(pair.opt(0), locals, scope))
                    result[key] = evaluate(pair.opt(1), locals, scope)
                }
                result
            }
            NexaDevExprKind.PAIR -> {
                val array = payload as? JSONArray ?: JSONArray()
                listOf(evaluate(array.opt(0), locals, scope), evaluate(array.opt(1), locals, scope))
            }
            NexaDevExprKind.TRIPLE -> {
                val array = payload as? JSONArray ?: JSONArray()
                listOf(
                    evaluate(array.opt(0), locals, scope),
                    evaluate(array.opt(1), locals, scope),
                    evaluate(array.opt(2), locals, scope),
                )
            }
            NexaDevExprKind.STATE, NexaDevExprKind.ANIMATED_STATE -> {
                val name = (payload as? JSONArray)?.optString(0) ?: payload?.toString() ?: ""
                val presented = if (kind == NexaDevExprKind.ANIMATED_STATE) {
                    locals["__nexa_presented_animated:$name"]
                } else {
                    null
                }
                presented ?: locals[name] ?: moduleValues[name] ?: state(name, scope)
            }
            NexaDevExprKind.LOCAL -> {
                val name = (payload as? JSONArray)?.optString(0) ?: payload?.toString() ?: ""
                locals[name] ?: JSONObject.NULL
            }
            NexaDevExprKind.THIS -> locals["this"] ?: JSONObject.NULL
            NexaDevExprKind.INTERPOLATION -> {
                val parts = payload as? JSONArray ?: JSONArray()
                buildString {
                    for (index in 0 until parts.length()) {
                        val part = parts.optJSONObject(index) ?: continue
                        when {
                            part.has("Literal") -> append(part.optString("Literal"))
                            part.has("Value") -> append(stringify(evaluate(part.opt("Value"), locals, scope)))
                        }
                    }
                }
            }
            NexaDevExprKind.ADD -> {
                val parts = payload as? JSONArray ?: JSONArray()
                val left = evaluate(parts.opt(0), locals, scope)
                val right = evaluate(parts.opt(1), locals, scope)
                if (left is String || right is String) {
                    stringify(left) + stringify(right)
                } else {
                    val sum = number(left) + number(right)
                    if (sum == sum.toLong().toDouble()) sum.toLong() else sum
                }
            }
            NexaDevExprKind.CONCAT -> {
                val parts = payload as? JSONArray ?: JSONArray()
                stringify(evaluate(parts.opt(0), locals, scope)) +
                    stringify(evaluate(parts.opt(1), locals, scope))
            }
            NexaDevExprKind.ARITHMETIC -> {
                val fields = payload as? JSONObject ?: JSONObject()
                arithmetic(
                    fields.optString("op"),
                    evaluate(fields.opt("left"), locals, scope),
                    evaluate(fields.opt("right"), locals, scope),
                    fields.optString("ty", "Int32"),
                )
            }
            NexaDevExprKind.NEGATE -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val type = fields.optString("ty", "Int32")
                arithmetic("Subtract", numericZero(type), evaluate(fields.opt("value"), locals, scope), type)
            }
            NexaDevExprKind.NOT -> !truthy(evaluate(payload, locals, scope))
            NexaDevExprKind.BINARY -> {
                val binary = payload as? JSONObject ?: JSONObject()
                val op = binary.optString("op")
                val left = evaluate(binary.opt("left"), locals, scope)
                val right = evaluate(binary.opt("right"), locals, scope)
                compare(op, left, right)
            }
            NexaDevExprKind.CONDITIONAL -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val condition = evaluate(fields.opt("condition"), locals, scope)
                val branch = if (truthy(condition)) fields.opt("then_value") else fields.opt("else_value")
                evaluate(branch, locals, scope)
            }
            NexaDevExprKind.SELECTION -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val selector = evaluate(fields.opt("value"), locals, scope)
                val cases = fields.optJSONArray("cases") ?: JSONArray()
                var result: Any? = null
                for (index in 0 until cases.length()) {
                    val case = cases.optJSONObject(index) ?: continue
                    val caseValue = evaluate(case.opt("value"), locals, scope)
                    if (compare("Equal", selector, caseValue)) {
                        result = evaluate(case.opt("result"), locals, scope)
                        break
                    }
                }
                result ?: fields.opt("else_value")?.let { evaluate(it, locals, scope) } ?: JSONObject.NULL
            }
            NexaDevExprKind.CONTAINS -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val item = evaluate(fields.opt("value"), locals, scope)
                val collection = evaluate(fields.opt("collection"), locals, scope)
                contains(item, collection)
            }
            NexaDevExprKind.COLLECTION_TRANSFORM -> {
                val transform = payload as? JSONObject ?: JSONObject()
                val collection = evaluate(transform.opt("collection"), locals, scope)
                val items = when (collection) {
                    is List<*> -> collection
                    is Set<*> -> collection.toList()
                    else -> emptyList<Any?>()
                }
                val closure = transform.optJSONObject("closure")?.optJSONObject(NexaDevExprKind.CLOSURE)
                val params = closure?.optJSONArray("parameters") ?: JSONArray()
                val body = closure?.opt("body")
                // Rebind one lexical scope as the collection advances. The
                // closure runs synchronously, so one overlay is safe to reuse
                // and avoids allocating/copying a locals map per row.
                val closureLocals = NexaDevScopedLocals(locals)
                fun applyClosure(item: Any?, accumulator: Any? = null): Any {
                    if (params.length() > 1 && accumulator != null) {
                        params.optString(0)?.let { closureLocals.bind(it, accumulator) }
                        params.optString(1)?.let { closureLocals.bind(it, item ?: JSONObject.NULL) }
                    } else if (params.length() > 0) {
                        params.optString(0)?.let { closureLocals.bind(it, item ?: JSONObject.NULL) }
                    }
                    return evaluate(body, closureLocals, scope)
                }
                when (transform.optString("operation")) {
                    NexaDevExprKind.MAP -> ArrayList<Any>(items.size).apply {
                        for (item in items) add(applyClosure(item))
                    }
                    "FlatMap" -> items.flatMap { applyClosure(it) as? List<*> ?: emptyList<Any?>() }
                    "Filter" -> items.filter { truthy(applyClosure(it)) }
                    "Reduce" -> {
                        var accumulator = evaluate(transform.opt("initial"), locals, scope)
                        for (item in items) accumulator = applyClosure(item, accumulator)
                        accumulator
                    }
                    "SortedBy" -> items.mapIndexed { index, item ->
                        Triple(index, item, applyClosure(item))
                    }.sortedWith { left, right ->
                        val comparison = compareSortable(left.third, right.third)
                        if (comparison == 0) left.first.compareTo(right.first) else comparison
                    }.map { it.second }
                    "GroupedBy" -> {
                        val groupIndexes = LinkedHashMap<Any, Int>()
                        val groups = mutableListOf<MutableList<Any?>>()
                        for (item in items) {
                            val key = applyClosure(item)
                            val index = groupIndexes[key] ?: groups.size.also {
                                groupIndexes[key] = it
                                groups.add(mutableListOf())
                            }
                            groups[index] += item
                        }
                        groups
                    }
                    else -> items
                }
            }
            NexaDevExprKind.COLLECTION_UTILITY -> {
                val utility = payload as? JSONObject ?: JSONObject()
                val collection = evaluate(utility.opt("collection"), locals, scope)
                val items = collection as? List<*> ?: emptyList<Any?>()
                when (utility.optString("operation")) {
                    "Random" -> items.randomOrNull() ?: JSONObject.NULL
                    "First" -> items.firstOrNull() ?: JSONObject.NULL
                    "Last" -> items.lastOrNull() ?: JSONObject.NULL
                    "Shuffled" -> items.shuffled()
                    "Reverse" -> items.reversed()
                    "Slice" -> {
                        val start = number(evaluate(utility.opt("start"), locals, scope)).toInt()
                        val end = number(evaluate(utility.opt("end"), locals, scope)).toInt()
                        val stop = end + if (utility.optBoolean("inclusive")) 1 else 0
                        items.slice(start until stop)
                    }
                    else -> emptyList<Any?>()
                }
            }
            NexaDevExprKind.CLOSURE -> payload ?: JSONObject.NULL
            NexaDevExprKind.INDEX -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val collection = evaluate(fields.opt("collection"), locals, scope)
                val indexValue = evaluate(fields.opt("index"), locals, scope)
                when (collection) {
                    is List<*> -> {
                        val index = (indexValue as? Number)?.toInt() ?: -1
                        collection.getOrNull(index) ?: JSONObject.NULL
                    }
                    is Map<*, *> -> collection[stringify(indexValue)] ?: JSONObject.NULL
                    else -> JSONObject.NULL
                }
            }
            NexaDevExprKind.MEMBER -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val base = evaluate(fields.opt("base"), locals, scope)
                val name = fields.optString("name")
                val kind = fields.optJSONObject("kind")
                if (fields.optBoolean("optional") && (base == null || base == JSONObject.NULL)) {
                    return JSONObject.NULL
                }
                when (fields.optString("kind")) {
                    "ResultIsSuccess" -> return (base as? Map<*, *>)?.containsKey("Ok") == true
                    "ResultValue" -> return (base as? Map<*, *>)?.get("Ok") ?: JSONObject.NULL
                    "ResultError" -> return (base as? Map<*, *>)?.get("Err") ?: JSONObject.NULL
                    "NetworkBody" -> return (base as? Map<*, *>)?.get("body") ?: (base as? Map<*, *>)?.get("text") ?: JSONObject.NULL
                    "NetworkStatusCode" -> return (base as? Map<*, *>)?.get("statusCode") ?: 0
                    "StringTrimmed" -> return (base as? String)?.trim() ?: JSONObject.NULL
                    "CollectionCount" -> return when (base) {
                        is Collection<*> -> base.size
                        is Map<*, *> -> base.size
                        is JSONObject -> base.length()
                        else -> JSONObject.NULL
                    }
                    "CollectionIsEmpty" -> return when (base) {
                        is Collection<*> -> base.isEmpty()
                        is Map<*, *> -> base.isEmpty()
                        is JSONObject -> base.length() == 0
                        else -> JSONObject.NULL
                    }
                    "SignalValue" -> return base ?: JSONObject.NULL
                }
                if (kind?.has("ClassStaticField") == true) {
                    val owner = fields.optJSONObject("base_type")?.optJSONObject("Class")?.optString("name").orEmpty()
                    return moduleValues["$owner::$name"] ?: JSONObject.NULL
                }
                val property = fields.optJSONObject("kind")?.optString("PluginField")
                if (!property.isNullOrEmpty()) {
                    val result = NexaDevPluginBridge.readInstanceProperty(base, property)
                    if (result.first) return result.second
                }
                when (name) {
                    "trimmed" -> (base as? String)?.trim() ?: JSONObject.NULL
                    "count" -> when (base) {
                        is Collection<*> -> base.size
                        is Map<*, *> -> base.size
                        is JSONObject -> base.length()
                        else -> JSONObject.NULL
                    }
                    "isEmpty" -> when (base) {
                        is Collection<*> -> base.isEmpty()
                        is Map<*, *> -> base.isEmpty()
                        is JSONObject -> base.length() == 0
                        else -> JSONObject.NULL
                    }
                    else -> when (base) {
                        is NexaDevUserClassInstance -> base.fields[name] ?: JSONObject.NULL
                        is NexaDevDynamicRow -> base.fields[name] ?: JSONObject.NULL
                        is Map<*, *> -> base[name] ?: JSONObject.NULL
                        is JSONObject -> base.opt(name) ?: JSONObject.NULL
                        is List<*> -> when (name) {
                            "first" -> base.getOrNull(0) ?: JSONObject.NULL
                            "second" -> base.getOrNull(1) ?: JSONObject.NULL
                            "third" -> base.getOrNull(2) ?: JSONObject.NULL
                            else -> base.getOrNull(name.toIntOrNull() ?: -1) ?: JSONObject.NULL
                        }
                        else -> JSONObject.NULL
                    }
                }
            }
            NexaDevExprKind.RANGE -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val start = number(evaluate(fields.opt("start"), locals, scope)).toLong()
                val end = number(evaluate(fields.opt("end"), locals, scope)).toLong()
                val step = maxOf(1L, kotlin.math.abs(number(evaluate(fields.opt("step"), locals, scope)).toLong()))
                val inclusive = fields.optBoolean("inclusive", false)
                val boundary = if (inclusive && end >= start) end + 1 else end
                (start until boundary step step).map { it.toDouble() }
            }
            NexaDevExprKind.NULL -> JSONObject.NULL
            // A byte buffer crosses the hot-reload boundary as base64 text,
            // which is the one representation both dev runtimes agree on.
            NexaDevExprKind.BYTES_FROM_TEXT -> {
                val text = evaluate((payload as? JSONObject)?.opt("text"), locals, scope)
                (text as? String ?: "").toByteArray(Charsets.UTF_8).toBase64()
            }
            NexaDevExprKind.BYTES_FROM_ARRAY -> {
                val values = evaluate((payload as? JSONObject)?.opt("values"), locals, scope) as? JSONArray ?: JSONArray()
                val bytes = ByteArray(values.length()) { index ->
                    number(values.opt(index)).toInt().toByte()
                }
                bytes.toBase64()
            }
            NexaDevExprKind.BYTES_COUNT -> {
                val bytes = evaluate((payload as? JSONObject)?.opt("bytes"), locals, scope)
                val decoded = (bytes as? String ?: "").fromBase64()
                decoded.size
            }
            NexaDevExprKind.TIME_CALL -> evaluateTimeCall(payload as? JSONObject, locals, scope)
            NexaDevExprKind.LOG_CALL -> {
                val logCall = payload as? JSONObject ?: JSONObject()
                val message = stringify(evaluate(logCall.opt("message"), locals, scope))
                when (logCall.optString("method")) {
                    "Info" -> android.util.Log.i("Nexa", message)
                    "Warning" -> android.util.Log.w("Nexa", message)
                    "Error" -> android.util.Log.e("Nexa", message)
                }
                JSONObject.NULL
            }
            NexaDevExprKind.COALESCE -> {
                val parts = payload as? JSONArray ?: JSONArray()
                val first = evaluate(parts.opt(0), locals, scope)
                if (first === JSONObject.NULL) evaluate(parts.opt(1), locals, scope) else first
            }
            NexaDevExprKind.RESULT_OK -> mapOf("Ok" to evaluate((payload as? JSONObject)?.opt("value"), locals, scope))
            NexaDevExprKind.RESULT_ERR -> mapOf("Err" to evaluate((payload as? JSONObject)?.opt("error"), locals, scope))
            NexaDevExprKind.TRY -> {
                val result = evaluate((payload as? JSONObject)?.opt("expr"), locals, scope)
                (result as? Map<*, *>)?.get("Ok") ?: JSONObject.NULL
            }
            NexaDevExprKind.LOCATED -> {
                val fields = payload as? JSONObject ?: JSONObject()
                try {
                    evaluate(fields.opt("expression"), locals, scope).also {
                        attachPendingPluginFailureLocation(fields, pendingPluginFailure)
                    }
                } catch (error: Throwable) {
                    throw locateExpressionFailure(fields, error)
                }
            }
            NexaDevExprKind.CALL -> invokeFunction(payload as? JSONObject ?: JSONObject(), locals, scope)
            NexaDevExprKind.NATIVE_CALL -> invokeNativeSync(payload as? JSONObject ?: JSONObject(), locals, scope)
            NexaDevExprKind.PATH_JOIN -> {
                val join = payload as? JSONObject ?: JSONObject()
                invokeNativeSync(
                    nativeCall(
                        "Path",
                        "join",
                        JSONArray().put(argument("path", join.opt("path"))).put(argument("component", join.opt("component"))),
                    ),
                    locals,
                    scope,
                )
            }
            NexaDevExprKind.FILE_EXISTS -> {
                val file = payload as? JSONObject ?: JSONObject()
                invokeNativeSync(
                    nativeCall("File", "exists", JSONArray().put(argument("path", file.opt("path")))),
                    locals,
                    scope,
                )
            }
            else -> JSONObject.NULL
        }
    }

    suspend fun evaluateAsync(raw: Any?, locals: Map<String, Any>, scope: String): Any {
        val rawExpression = raw as? JSONObject
        if (rawExpression != null) {
            expressionProgram(rawExpression)?.let { return it.evaluate(this, locals, scope) }
        }
        val expression = when (raw) {
            is JSONObject -> raw
            is String -> return evaluate(raw, locals, scope)
            else -> return raw ?: JSONObject.NULL
        }
        val iterator = expression.keys()
        if (!iterator.hasNext()) return JSONObject.NULL
        val kind = iterator.next()
        val payload = expression.opt(kind)
        return when (kind) {
            NexaDevExprKind.ENUM_VALUE, NexaDevExprKind.PLUGIN_ENUM_VALUE -> (payload as? JSONObject)?.optString("case_name") ?: ""
            NexaDevExprKind.PLUGIN_ENUM_CONSTRUCTOR -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val rawArguments = fields.optJSONArray("arguments") ?: JSONArray()
                val arguments = ArrayList<Any>(rawArguments.length())
                for (index in 0 until rawArguments.length()) {
                    arguments += evaluateAsync(rawArguments.opt(index), locals, scope)
                }
                mapOf(
                    "__nexaEnum" to "${fields.optString("namespace")}.${fields.optString("enum_name")}",
                    "case_name" to fields.optString("case_name"),
                    "arguments" to arguments,
                )
            }
            NexaDevExprKind.PLUGIN_ENUM_OPTIONAL_CONSTRUCTOR -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val value = evaluateAsync(fields.opt("value"), locals, scope)
                val isNull = value === JSONObject.NULL
                mapOf(
                    "__nexaEnum" to "${fields.optString("namespace")}.${fields.optString("enum_name")}",
                    "case_name" to fields.optString(if (isNull) "null_case_name" else "case_name"),
                    "arguments" to if (isNull) emptyList<Any>() else listOf(value),
                )
            }
            NexaDevExprKind.AWAIT, NexaDevExprKind.TRY_AWAIT -> evaluateAsync(payload, locals, scope)
            NexaDevExprKind.NAVIGATION_PUSH_FOR_RESULT -> {
                val push = payload as? JSONObject ?: JSONObject()
                val destination = push.optInt("destination", -1)
                val rawArguments = push.optJSONArray("arguments") ?: JSONArray()
                pushNavigationForResult(destination, rawArguments, locals, scope)
            }
            NexaDevExprKind.TIME_CALL -> {
                val call = payload as? JSONObject ?: JSONObject()
                val method = call.optString("method")
                val rawArguments = call.optJSONArray("arguments") ?: JSONArray()
                val arguments = ArrayList<Any>(rawArguments.length())
                for (index in 0 until rawArguments.length()) {
                    arguments += evaluateAsync(rawArguments.opt(index), locals, scope)
                }
                val first = arguments.firstOrNull()
                when (method) {
                    "Now" -> System.currentTimeMillis()
                    "Monotonic" -> System.nanoTime()
                    "Elapsed" -> System.nanoTime() - ((first as? Number)?.toLong() ?: 0L)
                    "ElapsedSeconds" -> (System.nanoTime() - ((first as? Number)?.toLong() ?: 0L)).toDouble() / 1_000_000_000.0
                    "Sleep" -> {
                        kotlinx.coroutines.delay((first as? Number)?.toLong() ?: 0L)
                        JSONObject.NULL
                    }
                    "Iso8601" -> (first as? Number)?.toLong()?.let { nexaDevIso8601(it) } ?: JSONObject.NULL
                    "Iso8601ToMillis" -> (first as? String)?.let { nexaDevIso8601ToMillis(it) } ?: JSONObject.NULL
                    "StartOfDay" -> (first as? Number)?.toLong()?.let { nexaDevStartOfDay(it) } ?: JSONObject.NULL
                    "AddCalendarDays" -> {
                        val timestamp = (arguments.getOrNull(0) as? Number)?.toLong()
                        val days = (arguments.getOrNull(1) as? Number)?.toInt()
                        if (timestamp != null && days != null) nexaDevAddCalendarDays(timestamp, days)
                        else JSONObject.NULL
                    }
                    "LocalizedDate" -> (first as? Number)?.toLong()?.let(::nexaDevLocalizedDate) ?: JSONObject.NULL
                    "LocalizedLongDate" -> {
                        val timestamp = (arguments.getOrNull(0) as? Number)?.toLong()
                        val locale = arguments.getOrNull(1) as? String
                        if (timestamp != null && locale != null) nexaDevLocalizedLongDate(timestamp, locale)
                        else JSONObject.NULL
                    }
                    "LocalizedTime" -> (first as? Number)?.toLong()?.let(::nexaDevLocalizedTime) ?: JSONObject.NULL
                    "LocalizedDateTime" -> (first as? Number)?.toLong()?.let(::nexaDevLocalizedDateTime) ?: JSONObject.NULL
                    "Format" -> {
                        val timestamp = (arguments.getOrNull(0) as? Number)?.toLong()
                        val pattern = arguments.getOrNull(1) as? String
                        if (timestamp != null && pattern != null) nexaDevFormatDate(timestamp, pattern)
                        else JSONObject.NULL
                    }
                    "FormatDuration" -> (first as? Number)?.toDouble()?.let(::nexaDevFormatDuration) ?: JSONObject.NULL
                    else -> JSONObject.NULL
                }
            }
            NexaDevExprKind.CALL -> invokeFunctionAsync(payload as? JSONObject ?: JSONObject(), locals, scope)
            NexaDevExprKind.LOG_CALL -> {
                val call = payload as? JSONObject ?: JSONObject()
                val message = stringify(evaluateAsync(call.opt("message"), locals, scope))
                val severity = call.optString("method", "Info")
                when (severity) {
                    "Debug" -> android.util.Log.d("Nexa", message)
                    "Warning" -> android.util.Log.w("Nexa", message)
                    "Error" -> android.util.Log.e("Nexa", message)
                    else -> android.util.Log.i("Nexa", message)
                }
                JSONObject.NULL
            }
            NexaDevExprKind.LOCATED -> {
                val fields = payload as? JSONObject ?: JSONObject()
                try {
                    evaluateAsync(fields.opt("expression"), locals, scope).also {
                        attachPendingPluginFailureLocation(fields, pendingPluginFailure)
                    }
                } catch (error: Throwable) {
                    throw locateExpressionFailure(fields, error)
                }
            }
            NexaDevExprKind.NATIVE_CALL -> invokeNativeAsync(payload as? JSONObject ?: JSONObject(), locals, scope)
            NexaDevExprKind.NETWORK_FETCH, NexaDevExprKind.NETWORK_DOWNLOAD -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val request = if (kind == NexaDevExprKind.NETWORK_DOWNLOAD) fields.optJSONObject("request") ?: JSONObject() else fields
                val name = if (kind == NexaDevExprKind.NETWORK_DOWNLOAD) "download" else "fetch"
                val arguments = JSONArray()
                    .put(argument("url", request.opt("url")))
                    .put(argument("method", request.opt("method")))
                    .put(argument("headers", request.opt("headers")))
                    .put(argument("timeout", request.opt("timeout")))
                    .put(argument("cachePolicy", request.opt("cache_policy")))
                    .put(argument("followRedirects", request.opt("follow_redirects")))
                    .put(argument("maxResponseBytes", request.opt("max_response_bytes")))
                    .put(argument("certificatePins", request.opt("certificate_pins")))
                if (kind == NexaDevExprKind.NETWORK_DOWNLOAD) arguments.put(argument("destinationPath", fields.opt("destination")))
                arguments.put(argument("body", request.opt("body")))
                invokeNativeAsync(nativeCall("Network", name, arguments), locals, scope)
            }
            NexaDevExprKind.PATH_JOIN -> {
                val join = payload as? JSONObject ?: JSONObject()
                invokeNativeAsync(
                    nativeCall(
                        "Path",
                        "join",
                        JSONArray().put(argument("path", join.opt("path"))).put(argument("component", join.opt("component"))),
                    ),
                    locals,
                    scope,
                )
            }
            NexaDevExprKind.FILE_EXISTS, NexaDevExprKind.FILE_READ_TEXT, NexaDevExprKind.FILE_READ_BYTES, NexaDevExprKind.FILE_WRITE_TEXT, NexaDevExprKind.FILE_WRITE_BYTES, NexaDevExprKind.FILE_DELETE -> {
                val file = payload as? JSONObject ?: JSONObject()
                val name = when (kind) {
                    NexaDevExprKind.FILE_EXISTS -> "exists"
                    NexaDevExprKind.FILE_READ_TEXT -> "readText"
                    NexaDevExprKind.FILE_READ_BYTES -> "readBytes"
                    NexaDevExprKind.FILE_WRITE_TEXT -> "writeText"
                    NexaDevExprKind.FILE_WRITE_BYTES -> "writeBytes"
                    else -> "delete"
                }
                val arguments = JSONArray().put(argument("path", file.opt("path")))
                if (kind == NexaDevExprKind.FILE_WRITE_TEXT || kind == NexaDevExprKind.FILE_WRITE_BYTES) {
                    arguments.put(argument("contents", file.opt("contents")))
                }
                invokeNativeAsync(nativeCall("File", name, arguments), locals, scope)
            }
            NexaDevExprKind.PERMISSION_OP -> {
                val operation = payload as? JSONObject ?: JSONObject()
                val name = when (operation.optString("op")) {
                    "Request" -> "request"
                    "Status" -> "status"
                    else -> error("Unsupported permission operation")
                }
                invokeNativeAsync(
                    nativeCall("Permissions", name, JSONArray().put(argument("permission", operation.opt("permission")))),
                    locals,
                    scope,
                )
            }
            NexaDevExprKind.MEMBER -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val base = evaluateAsync(fields.opt("base"), locals, scope)
                val memberName = fields.optString("name")
                val kind = fields.optJSONObject("kind")
                if (fields.optBoolean("optional") && (base == null || base == JSONObject.NULL)) {
                    return JSONObject.NULL
                }
                when (fields.optString("kind")) {
                    "ResultIsSuccess" -> return (base as? Map<*, *>)?.containsKey("Ok") == true
                    "ResultValue" -> return (base as? Map<*, *>)?.get("Ok") ?: JSONObject.NULL
                    "ResultError" -> return (base as? Map<*, *>)?.get("Err") ?: JSONObject.NULL
                    "NetworkBody" -> return (base as? Map<*, *>)?.get("body") ?: (base as? Map<*, *>)?.get("text") ?: JSONObject.NULL
                    "NetworkStatusCode" -> return (base as? Map<*, *>)?.get("statusCode") ?: 0
                    "StringTrimmed" -> return (base as? String)?.trim() ?: JSONObject.NULL
                    "CollectionCount" -> return when (base) {
                        is Collection<*> -> base.size
                        is Map<*, *> -> base.size
                        is JSONObject -> base.length()
                        else -> JSONObject.NULL
                    }
                    "CollectionIsEmpty" -> return when (base) {
                        is Collection<*> -> base.isEmpty()
                        is Map<*, *> -> base.isEmpty()
                        is JSONObject -> base.length() == 0
                        else -> JSONObject.NULL
                    }
                    "SignalValue" -> return base ?: JSONObject.NULL
                }
                if (kind?.has("ClassStaticField") == true) {
                    val owner = fields.optJSONObject("base_type")?.optJSONObject("Class")?.optString("name").orEmpty()
                    return moduleValues["$owner::$memberName"] ?: JSONObject.NULL
                }
                val property = fields.optJSONObject("kind")?.optString("PluginField")
                if (!property.isNullOrEmpty()) {
                    val result = NexaDevPluginBridge.readInstanceProperty(base, property)
                    if (result.first) return result.second
                }
                when (memberName) {
                    "trimmed" -> (base as? String)?.trim() ?: JSONObject.NULL
                    "count" -> when (base) {
                        is Collection<*> -> base.size
                        is Map<*, *> -> base.size
                        is JSONObject -> base.length()
                        else -> JSONObject.NULL
                    }
                    "isEmpty" -> when (base) {
                        is Collection<*> -> base.isEmpty()
                        is Map<*, *> -> base.isEmpty()
                        is JSONObject -> base.length() == 0
                        else -> JSONObject.NULL
                    }
                    else -> when (base) {
                        is NexaDevUserClassInstance -> base.fields[memberName] ?: JSONObject.NULL
                        is NexaDevDynamicRow -> base.fields[memberName] ?: JSONObject.NULL
                        is Map<*, *> -> base[memberName] ?: JSONObject.NULL
                        is JSONObject -> base.opt(memberName) ?: JSONObject.NULL
                        is List<*> -> when (memberName) {
                            "first" -> base.getOrNull(0) ?: JSONObject.NULL
                            "second" -> base.getOrNull(1) ?: JSONObject.NULL
                            "third" -> base.getOrNull(2) ?: JSONObject.NULL
                            else -> base.getOrNull(memberName.toIntOrNull() ?: -1) ?: JSONObject.NULL
                        }
                        else -> JSONObject.NULL
                    }
                }
            }
            NexaDevExprKind.ARRAY, NexaDevExprKind.SET -> {
                val array = payload as? JSONArray ?: JSONArray()
                val list = (0 until array.length()).map { evaluateAsync(array.opt(it), locals, scope) }
                if (kind == NexaDevExprKind.SET) list.toSet() else list
            }
            NexaDevExprKind.PAIR, NexaDevExprKind.TRIPLE -> {
                val array = payload as? JSONArray ?: JSONArray()
                val required = if (kind == NexaDevExprKind.PAIR) 2 else 3
                val values = ArrayList<Any>(required)
                for (index in 0 until required) {
                    values += if (index < array.length()) evaluateAsync(array.opt(index), locals, scope) else JSONObject.NULL
                }
                values
            }
            NexaDevExprKind.MAP -> {
                val array = payload as? JSONArray ?: JSONArray()
                val result = mutableMapOf<String, Any>()
                for (index in 0 until array.length()) {
                    val pair = array.optJSONArray(index) ?: continue
                    val key = stringify(evaluateAsync(pair.opt(0), locals, scope))
                    result[key] = evaluateAsync(pair.opt(1), locals, scope)
                }
                result
            }
            NexaDevExprKind.ADD -> {
                val parts = payload as? JSONArray ?: JSONArray()
                val left = evaluateAsync(parts.opt(0), locals, scope)
                val right = evaluateAsync(parts.opt(1), locals, scope)
                if (left is String || right is String) {
                    stringify(left) + stringify(right)
                } else {
                    val sum = number(left) + number(right)
                    if (sum == sum.toLong().toDouble()) sum.toLong() else sum
                }
            }
            NexaDevExprKind.CONCAT -> {
                val parts = payload as? JSONArray ?: JSONArray()
                stringify(evaluateAsync(parts.opt(0), locals, scope)) +
                    stringify(evaluateAsync(parts.opt(1), locals, scope))
            }
            NexaDevExprKind.ARITHMETIC -> {
                val fields = payload as? JSONObject ?: JSONObject()
                arithmetic(
                    fields.optString("op"),
                    evaluateAsync(fields.opt("left"), locals, scope),
                    evaluateAsync(fields.opt("right"), locals, scope),
                    fields.optString("ty", "Int32"),
                )
            }
            NexaDevExprKind.NEGATE -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val type = fields.optString("ty", "Int32")
                arithmetic("Subtract", numericZero(type), evaluateAsync(fields.opt("value"), locals, scope), type)
            }
            NexaDevExprKind.NOT -> !truthy(evaluateAsync(payload, locals, scope))
            NexaDevExprKind.BINARY -> {
                val binary = payload as? JSONObject ?: JSONObject()
                val op = binary.optString("op")
                val left = evaluateAsync(binary.opt("left"), locals, scope)
                if (op == "And" && !truthy(left)) return false
                if (op == "Or" && truthy(left)) return true
                val right = evaluateAsync(binary.opt("right"), locals, scope)
                compare(op, left, right)
            }
            NexaDevExprKind.INTERPOLATION -> {
                val parts = payload as? JSONArray ?: JSONArray()
                buildString {
                    for (index in 0 until parts.length()) {
                        val part = parts.optJSONObject(index) ?: continue
                        when {
                            part.has("Literal") -> append(part.optString("Literal"))
                            part.has("Value") -> append(stringify(evaluateAsync(part.opt("Value"), locals, scope)))
                        }
                    }
                }
            }
            NexaDevExprKind.INDEX -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val collection = evaluateAsync(fields.opt("collection"), locals, scope)
                val indexValue = evaluateAsync(fields.opt("index"), locals, scope)
                when (collection) {
                    is List<*> -> collection.getOrNull((indexValue as? Number)?.toInt() ?: -1) ?: JSONObject.NULL
                    is Map<*, *> -> collection[stringify(indexValue)] ?: JSONObject.NULL
                    else -> JSONObject.NULL
                }
            }
            NexaDevExprKind.RANGE -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val start = number(evaluateAsync(fields.opt("start"), locals, scope)).toInt()
                val end = number(evaluateAsync(fields.opt("end"), locals, scope)).toInt()
                val stepValue = fields.opt("step")?.let { number(evaluateAsync(it, locals, scope)).toInt() } ?: 1
                val step = maxOf(1, kotlin.math.abs(stepValue))
                if (kotlin.math.abs(end.toLong() - start.toLong()) >= 100_000L) return emptyList<Int>()
                val inclusive = fields.optBoolean("inclusive")
                val result = ArrayList<Int>()
                var current = start
                val ascending = start <= end
                while (if (ascending) current < end || (inclusive && current == end) else current > end) {
                    result += current
                    current = if (ascending) current + step else current - step
                    if (result.size >= 100_000) break
                }
                result
            }
            NexaDevExprKind.CONTAINS -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val value = evaluateAsync(fields.opt("value"), locals, scope)
                val collection = evaluateAsync(fields.opt("collection"), locals, scope)
                contains(value, collection)
            }
            NexaDevExprKind.COLLECTION_TRANSFORM -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val rawCollection = evaluateAsync(fields.opt("collection"), locals, scope)
                val items = when (rawCollection) {
                    is List<*> -> rawCollection
                    is Set<*> -> rawCollection.toList()
                    else -> emptyList<Any?>()
                }
                val closure = fields.optJSONObject("closure")?.optJSONObject(NexaDevExprKind.CLOSURE) ?: JSONObject()
                val parameters = closure.optJSONArray("parameters") ?: JSONArray()
                val body = closure.opt("body")
                suspend fun apply(item: Any?, accumulator: Any? = null): Any {
                    val closureLocals = locals.toMutableMap()
                    if (parameters.length() > 1 && accumulator != null) {
                        closureLocals[parameters.optString(0)] = accumulator
                        closureLocals[parameters.optString(1)] = item ?: JSONObject.NULL
                    } else if (parameters.length() > 0) {
                        closureLocals[parameters.optString(0)] = item ?: JSONObject.NULL
                    }
                    return evaluateAsync(body, closureLocals, scope)
                }
                when (fields.optString("operation")) {
                    NexaDevExprKind.MAP -> items.map { apply(it) }
                    "FlatMap" -> {
                        val flattened = ArrayList<Any?>()
                        for (item in items) flattened.addAll(apply(item) as? List<*> ?: emptyList<Any?>())
                        flattened
                    }
                    "Filter" -> {
                        val filtered = ArrayList<Any?>()
                        for (item in items) if (truthy(apply(item))) filtered += item
                        filtered
                    }
                    "Reduce" -> {
                        var accumulator = evaluateAsync(fields.opt("initial"), locals, scope)
                        for (item in items) accumulator = apply(item, accumulator)
                        accumulator
                    }
                    "SortedBy" -> {
                        val keyed = ArrayList<Triple<Int, Any?, Any>>()
                        for ((index, item) in items.withIndex()) {
                            keyed += Triple(index, item, apply(item))
                        }
                        keyed.sortedWith { left, right ->
                            val comparison = compareSortable(left.third, right.third)
                            if (comparison == 0) left.first.compareTo(right.first) else comparison
                        }.map { it.second }
                    }
                    "GroupedBy" -> {
                        val groupIndexes = LinkedHashMap<Any, Int>()
                        val groups = mutableListOf<MutableList<Any?>>()
                        for (item in items) {
                            val key = apply(item)
                            val index = groupIndexes[key] ?: groups.size.also {
                                groupIndexes[key] = it
                                groups.add(mutableListOf())
                            }
                            groups[index] += item
                        }
                        groups
                    }
                    else -> items
                }
            }
            NexaDevExprKind.COLLECTION_UTILITY -> {
                val utility = payload as? JSONObject ?: JSONObject()
                val values = evaluateAsync(utility.opt("collection"), locals, scope) as? List<*> ?: return emptyList<Any>()
                when (utility.optString("operation")) {
                    "Random" -> values.randomOrNull() ?: JSONObject.NULL
                    "First" -> values.firstOrNull() ?: JSONObject.NULL
                    "Last" -> values.lastOrNull() ?: JSONObject.NULL
                    "Shuffled" -> values.shuffled()
                    "Reverse" -> values.reversed()
                    "Slice" -> {
                        val start = number(evaluateAsync(utility.opt("start"), locals, scope)).toInt().coerceIn(0, values.size)
                        val end = number(evaluateAsync(utility.opt("end"), locals, scope)).toInt()
                        val stop = (end + if (utility.optBoolean("inclusive")) 1 else 0).coerceIn(start, values.size)
                        values.subList(start, stop)
                    }
                    else -> emptyList<Any>()
                }
            }
            NexaDevExprKind.BYTES_FROM_TEXT -> {
                val fields = payload as? JSONObject ?: JSONObject()
                (evaluateAsync(fields.opt("text"), locals, scope) as? String ?: "").toByteArray().toBase64()
            }
            NexaDevExprKind.BYTES_FROM_ARRAY -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val values = evaluateAsync(fields.opt("values"), locals, scope) as? List<*> ?: emptyList<Any>()
                values.map { stringify(it ?: JSONObject.NULL).toIntOrNull()?.toByte() ?: 0 }.toByteArray().toBase64()
            }
            NexaDevExprKind.BYTES_COUNT -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val rawBytes = evaluateAsync(fields.opt("bytes"), locals, scope) as? String
                rawBytes?.let { android.util.Base64.decode(it, android.util.Base64.DEFAULT).size } ?: 0
            }
            NexaDevExprKind.COALESCE -> {
                val parts = payload as? JSONArray ?: JSONArray()
                val value = evaluateAsync(parts.opt(0), locals, scope)
                if (value == JSONObject.NULL) evaluateAsync(parts.opt(1), locals, scope) else value
            }
            NexaDevExprKind.RESULT_OK, NexaDevExprKind.RESULT_ERR -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val key = if (kind == NexaDevExprKind.RESULT_OK) "value" else "error"
                mapOf((if (kind == NexaDevExprKind.RESULT_OK) "Ok" else "Err") to evaluateAsync(fields.opt(key), locals, scope))
            }
            NexaDevExprKind.TRY -> {
                val fields = payload as? JSONObject ?: JSONObject()
                (evaluateAsync(fields.opt("expr"), locals, scope) as? Map<*, *>)?.get("Ok") ?: JSONObject.NULL
            }
            NexaDevExprKind.IS_REGULAR_WIDTH, NexaDevExprKind.IS_COMPACT_WIDTH, NexaDevExprKind.IS_REGULAR_HEIGHT, NexaDevExprKind.IS_COMPACT_HEIGHT -> evaluate(raw, locals, scope)
            NexaDevExprKind.CONDITIONAL -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val condition = evaluateAsync(fields.opt("condition"), locals, scope)
                val branch = if (truthy(condition)) fields.opt("then_value") else fields.opt("else_value")
                evaluateAsync(branch, locals, scope)
            }
            NexaDevExprKind.SELECTION -> {
                val fields = payload as? JSONObject ?: JSONObject()
                val selector = evaluateAsync(fields.opt("value"), locals, scope)
                val cases = fields.optJSONArray("cases") ?: JSONArray()
                var result: Any? = null
                for (index in 0 until cases.length()) {
                    val case = cases.optJSONObject(index) ?: continue
                    val caseValue = evaluateAsync(case.opt("value"), locals, scope)
                    if (compare("Equal", selector, caseValue)) {
                        result = evaluateAsync(case.opt("result"), locals, scope)
                        break
                    }
                }
                result ?: fields.opt("else_value")?.let { evaluateAsync(it, locals, scope) } ?: JSONObject.NULL
            }
            else -> evaluate(raw, locals, scope)
        }
    }

    suspend fun invokeFunctionAsync(call: JSONObject, locals: Map<String, Any>, scope: String): Any {
        if (call.optBoolean("is_constructor")) {
            val pluginType = call.optJSONObject("return_type")?.optJSONObject("Plugin")
            if (pluginType != null) {
                val namespace = pluginType.optString("namespace")
                val className = pluginType.optString("name")
                val rawArguments = call.optJSONArray("arguments") ?: JSONArray()
                val arguments = ArrayList<Any>(rawArguments.length())
                for (index in 0 until rawArguments.length()) {
                    arguments += evaluateAsync(rawArguments.opt(index), locals, scope)
                }
                val result = NexaDevPluginBridge.construct(namespace, className, arguments)
                if (result.first) return result.second
            }
            val name = call.optString("name")
            val classType = call.optJSONObject("return_type")?.optJSONObject("Class") ?: classTypes[name]
            if (classType != null) {
                val arguments = call.optJSONArray("arguments") ?: JSONArray()
                val evaluated = ArrayList<Any>(arguments.length())
                for (index in 0 until arguments.length()) evaluated += evaluateAsync(arguments.opt(index), locals, scope)
                return constructUserClass(name, classType, evaluated, scope)
            }
            val fields = structConstructorFieldNames(call, name)
            if (fields != null) {
                val arguments = call.optJSONArray("arguments") ?: JSONArray()
                if (fields.size != arguments.length()) return JSONObject.NULL
                val instance = linkedMapOf<String, Any>()
                for (index in fields.indices) {
                    val fieldName = fields[index]
                    instance[fieldName] = evaluateAsync(arguments.opt(index), locals, scope)
                }
                return instance
            }
        }
        val name = call.optString("name")
        val declaration = functions[name] ?: return JSONObject.NULL
        if (!activeFunctions.add(name)) return JSONObject.NULL
        return try {
            val parameters = declaration.optJSONArray("parameters") ?: JSONArray()
            val arguments = call.optJSONArray("arguments") ?: JSONArray()
            val callLocals = NexaDevScopedLocals(locals)
            for (index in 0 until parameters.length()) {
                val parameterName = parameters.optJSONObject(index)?.optString("name") ?: continue
                callLocals[parameterName] = evaluateAsync(arguments.opt(index), callLocals, scope)
            }
            val functionLocals = declaration.optJSONArray("locals") ?: JSONArray()
            for (index in 0 until functionLocals.length()) {
                val local = functionLocals.optJSONObject(index) ?: continue
                val localName = local.optString("name")
                if (local.has("initial")) {
                    callLocals[localName] = evaluateAsync(local.get("initial"), callLocals, scope)
                }
            }
            val actions = declaration.optJSONArray("body_actions")
            if (actions != null) {
                when (val flow = performFunctionAsync(actions, scope, callLocals)) {
                    is NexaDevFunctionFlow.Returned -> flow.value
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Break, NexaDevFunctionFlow.Continue -> JSONObject.NULL
                }
            } else {
                evaluateAsync(declaration.opt("body"), callLocals, scope)
            }
        } finally {
            activeFunctions.remove(name)
        }
    }

    /**
     * Struct constructor calls carry their field layout in the typed return
     * type. Prefer that over the installed-module registry: initial state is
     * evaluated before prepareFullInstall commits the incoming registries.
     */
    private fun structConstructorFieldNames(call: JSONObject, name: String): List<String>? {
        val typedFields = call.optJSONObject("return_type")
            ?.optJSONObject("Struct")
            ?.optJSONArray("fields")
        if (typedFields != null) {
            return (0 until typedFields.length()).mapNotNull { index ->
                when (val field = typedFields.opt(index)) {
                    is JSONArray -> field.optString(0).takeIf(String::isNotEmpty)
                    is JSONObject -> field.optString("name").takeIf(String::isNotEmpty)
                    else -> null
                }
            }
        }
        val declarationFields = structs[name] ?: return null
        return (0 until declarationFields.length()).mapNotNull { index ->
            declarationFields.optJSONObject(index)?.optString("name")?.takeIf(String::isNotEmpty)
        }
    }

    internal fun invokeFunction(call: JSONObject, locals: Map<String, Any>, scope: String): Any {
        val name = call.optString("name")
        if (call.optBoolean("is_constructor")) {
            val pluginType = call.optJSONObject("return_type")?.optJSONObject("Plugin")
            if (pluginType != null) {
                val namespace = pluginType.optString("namespace")
                val className = pluginType.optString("name")
                val rawArguments = call.optJSONArray("arguments") ?: JSONArray()
                val arguments = (0 until rawArguments.length()).map {
                    evaluate(rawArguments.opt(it), locals, scope)
                }
                val result = NexaDevPluginBridge.construct(namespace, className, arguments)
                if (result.first) return result.second
            }
            val classType = call.optJSONObject("return_type")?.optJSONObject("Class") ?: classTypes[name]
            if (classType != null) {
                val arguments = call.optJSONArray("arguments") ?: JSONArray()
                val evaluated = ArrayList<Any>(arguments.length())
                for (index in 0 until arguments.length()) evaluated += evaluate(arguments.opt(index), locals, scope)
                return constructUserClass(name, classType, evaluated, scope)
            }
            val arguments = call.optJSONArray("arguments") ?: JSONArray()
            val fields = structConstructorFieldNames(call, name) ?: return JSONObject.NULL
            if (fields.size != arguments.length()) return JSONObject.NULL
            val result = mutableMapOf<String, Any>()
            for (index in fields.indices) {
                val fieldName = fields[index]
                result[fieldName] = evaluate(arguments.opt(index), locals, scope)
            }
            return result
        }
        observeFunction(name)
        val declaration = functions[name] ?: return JSONObject.NULL
        if (!activeFunctions.add(name)) return JSONObject.NULL
        return try {
            val parameters = declaration.optJSONArray("parameters") ?: JSONArray()
            val arguments = call.optJSONArray("arguments") ?: JSONArray()
            val callLocals = NexaDevScopedLocals(locals)
            for (index in 0 until parameters.length()) {
                val parameterName = parameters.optJSONObject(index)?.optString("name") ?: continue
                callLocals[parameterName] = evaluate(arguments.opt(index), callLocals, scope)
            }
            val functionLocals = declaration.optJSONArray("locals") ?: JSONArray()
            for (index in 0 until functionLocals.length()) {
                val local = functionLocals.optJSONObject(index) ?: continue
                val localName = local.optString("name")
                if (local.has("initial")) {
                    callLocals[localName] = evaluate(local.get("initial"), callLocals, scope)
                }
            }
            val actions = declaration.optJSONArray("body_actions")
            if (actions != null) {
                when (val flow = performFunction(actions, scope, callLocals, reuseLocals = true)) {
                    is NexaDevFunctionFlow.Returned -> flow.value
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Break, NexaDevFunctionFlow.Continue -> JSONObject.NULL
                }
            } else {
                evaluate(declaration.opt("body"), callLocals, scope)
            }
        } finally {
            activeFunctions.remove(name)
        }
    }

    private fun constructUserClass(
        className: String,
        classType: JSONObject,
        arguments: List<Any>,
        scope: String,
    ): Any {
        val typeFields = classType.optJSONArray("fields") ?: JSONArray()
        val constructorCount = classType.optInt("constructor_parameter_count", typeFields.length())
        if (constructorCount != arguments.size || constructorCount > typeFields.length()) {
            return JSONObject.NULL
        }
        val fields = linkedMapOf<String, Any>()
        val initializerLocals = moduleValues.toMutableMap()
        for (index in 0 until minOf(constructorCount, typeFields.length(), arguments.size)) {
            val field = typeFields.optJSONArray(index) ?: continue
            val fieldName = field.optString(0)
            val value = arguments[index]
            fields[fieldName] = value
            initializerLocals[fieldName] = value
        }
        val initializers = functions.toSortedMap().values.firstOrNull { method ->
            method.optJSONObject("receiver")?.optJSONObject("Class")?.optString("name") == className
        }?.optJSONArray("class_initializers") ?: JSONArray()
        for (index in 0 until initializers.length()) {
            val field = initializers.optJSONObject(index) ?: continue
            val fieldName = field.optString("name")
            val value = evaluate(field.opt("initial"), initializerLocals, scope)
            fields[fieldName] = value
            initializerLocals[fieldName] = value
        }
        return NexaDevUserClassInstance(className, fields)
    }

    internal fun invokeUserClassMethod(
        namespace: String,
        methodName: String,
        receiver: Any?,
        arguments: Map<String, Any>,
        scope: String,
    ): Pair<Boolean, Any> {
        val className = namespace.removePrefix("__NexaUserClass:")
        val instance = receiver as? NexaDevUserClassInstance ?: return false to JSONObject.NULL
        if (instance.className != className) return false to JSONObject.NULL
        val fullName = "$className.$methodName"
        val declaration = functions[fullName] ?: return false to JSONObject.NULL
        if (!activeFunctions.add(fullName)) return true to JSONObject.NULL
        return try {
            val callLocals = instance.fields.toMutableMap()
            callLocals["this"] = instance
            val parameters = declaration.optJSONArray("parameters") ?: JSONArray()
            for (index in 0 until parameters.length()) {
                val parameterName = parameters.optJSONObject(index)?.optString("name") ?: continue
                callLocals[parameterName] = arguments[parameterName] ?: JSONObject.NULL
            }
            val functionLocals = declaration.optJSONArray("locals") ?: JSONArray()
            for (index in 0 until functionLocals.length()) {
                val local = functionLocals.optJSONObject(index) ?: continue
                val localName = local.optString("name")
                if (local.has("initial")) callLocals[localName] = evaluate(local.opt("initial"), callLocals, scope)
            }
            val actions = declaration.optJSONArray("body_actions")
            if (actions != null) {
                when (val flow = performFunction(actions, scope, callLocals)) {
                    is NexaDevFunctionFlow.Returned -> true to flow.value
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Break, NexaDevFunctionFlow.Continue ->
                        true to JSONObject.NULL
                }
            } else {
                true to evaluate(declaration.opt("body"), callLocals, scope)
            }
        } finally {
            activeFunctions.remove(fullName)
        }
    }

    internal suspend fun invokeUserClassMethodAsync(
        namespace: String,
        methodName: String,
        receiver: Any?,
        arguments: Map<String, Any>,
        locals: Map<String, Any>,
        scope: String,
    ): Pair<Boolean, Any> {
        val className = namespace.removePrefix("__NexaUserClass:")
        val instance = receiver as? NexaDevUserClassInstance ?: return false to JSONObject.NULL
        if (instance.className != className) return false to JSONObject.NULL
        val fullName = "$className.$methodName"
        val declaration = functions[fullName] ?: return false to JSONObject.NULL
        if (!activeFunctions.add(fullName)) return true to JSONObject.NULL
        return try {
            val callLocals = NexaDevScopedLocals(locals)
            callLocals["this"] = instance
            callLocals.putAll(instance.fields)
            val parameters = declaration.optJSONArray("parameters") ?: JSONArray()
            for (index in 0 until parameters.length()) {
                val parameterName = parameters.optJSONObject(index)?.optString("name") ?: continue
                callLocals[parameterName] = arguments[parameterName] ?: JSONObject.NULL
            }
            val functionLocals = declaration.optJSONArray("locals") ?: JSONArray()
            for (index in 0 until functionLocals.length()) {
                val local = functionLocals.optJSONObject(index) ?: continue
                val localName = local.optString("name")
                if (local.has("initial")) {
                    callLocals[localName] = evaluateAsync(local.opt("initial"), callLocals, scope)
                }
            }
            val actions = declaration.optJSONArray("body_actions")
            if (actions != null) {
                when (val flow = performFunctionAsync(actions, scope, callLocals)) {
                    is NexaDevFunctionFlow.Returned -> true to flow.value
                    NexaDevFunctionFlow.Normal, NexaDevFunctionFlow.Break, NexaDevFunctionFlow.Continue ->
                        true to JSONObject.NULL
                }
            } else {
                true to evaluateAsync(declaration.opt("body"), callLocals, scope)
            }
        } finally {
            activeFunctions.remove(fullName)
        }
    }

    fun stringify(value: Any): String = when (value) {
        JSONObject.NULL -> "null"
        is Number -> if (value.toDouble() == value.toLong().toDouble()) value.toLong().toString() else value.toString()
        else -> value.toString()
    }

    private fun ByteArray.toBase64(): String =
        android.util.Base64.encodeToString(this, android.util.Base64.NO_WRAP)

    private fun String.fromBase64(): ByteArray =
        android.util.Base64.decode(this, android.util.Base64.NO_WRAP)

    internal fun compare(op: String, left: Any, right: Any): Boolean = when (op) {
        "And" -> truthy(left) && truthy(right)
        "Or" -> truthy(left) || truthy(right)
        "Equal" -> stringify(left) == stringify(right)
        "NotEqual" -> stringify(left) != stringify(right)
        "Less" -> number(left) < number(right)
        "LessEqual" -> number(left) <= number(right)
        "Greater" -> number(left) > number(right)
        "GreaterEqual" -> number(left) >= number(right)
        NexaDevExprKind.CONTAINS -> contains(left, right)
        else -> false
    }

    private fun compareSortable(left: Any?, right: Any?): Int = when {
        left is String && right is String -> left.compareTo(right)
        else -> number(left ?: JSONObject.NULL).compareTo(number(right ?: JSONObject.NULL))
    }

    internal fun truthy(value: Any?): Boolean = when (value) {
        null, JSONObject.NULL -> false
        is Boolean -> value
        is Number -> value.toDouble() != 0.0
        is String -> value.isNotEmpty()
        else -> true
    }

    internal fun contains(value: Any?, collection: Any?): Boolean = when (collection) {
        is List<*> -> collection.any { stringify(it ?: JSONObject.NULL) == stringify(value ?: JSONObject.NULL) }
        is Set<*> -> collection.any { stringify(it ?: JSONObject.NULL) == stringify(value ?: JSONObject.NULL) }
        is Map<*, *> -> collection.containsKey(stringify(value ?: JSONObject.NULL))
        is String -> collection.contains(stringify(value ?: JSONObject.NULL))
        else -> false
    }

    internal fun number(value: Any): Double = when (value) {
        is Number -> value.toDouble()
        is String -> value.toDoubleOrNull() ?: 0.0
        else -> 0.0
    }

    private fun numericZero(type: String): Any = when {
        type == "Float32" -> 0f
        type == "Float64" -> 0.0
        type.startsWith("UInt") && type != "UInt64" -> 0u
        type == "UInt64" -> 0uL
        else -> 0L
    }

    private fun arithmetic(op: String, left: Any?, right: Any?, type: String): Any {
        if (type == "Float32") {
            val lhs = number(left ?: 0).toFloat()
            val rhs = number(right ?: 0).toFloat()
            return when (op) {
                "Subtract" -> lhs - rhs
                "Multiply" -> lhs * rhs
                "Divide" -> lhs / rhs
                "Remainder" -> lhs % rhs
                else -> 0f
            }
        }
        if (type == "Float64") {
            val lhs = number(left ?: 0)
            val rhs = number(right ?: 0)
            return when (op) {
                "Subtract" -> lhs - rhs
                "Multiply" -> lhs * rhs
                "Divide" -> lhs / rhs
                "Remainder" -> lhs % rhs
                else -> 0.0
            }
        }
        if (type.startsWith("UInt")) {
            val lhs = unsignedInteger(left ?: 0)
            val rhs = unsignedInteger(right ?: 0)
            val result = when (op) {
                "Subtract" -> lhs - rhs
                "Multiply" -> lhs * rhs
                "Divide" -> if (rhs == 0uL) 0uL else lhs / rhs
                "Remainder" -> if (rhs == 0uL) 0uL else lhs % rhs
                else -> 0uL
            }
            return when (type) {
                "UInt8" -> result.toUByte()
                "UInt16" -> result.toUShort()
                "UInt32" -> result.toUInt()
                else -> result
            }
        }
        val lhs = signedInteger(left ?: 0)
        val rhs = signedInteger(right ?: 0)
        val result = when (op) {
            "Subtract" -> lhs - rhs
            "Multiply" -> lhs * rhs
            "Divide" -> if (rhs == 0L) 0L else lhs / rhs
            "Remainder" -> if (rhs == 0L) 0L else lhs % rhs
            else -> 0L
        }
        return when (type) {
            "Int8" -> result.toByte()
            "Int16" -> result.toShort()
            "Int32" -> result.toInt()
            else -> result
        }
    }

    private fun signedInteger(value: Any): Long = when (value) {
        is Byte -> value.toLong()
        is Short -> value.toLong()
        is Int -> value.toLong()
        is Long -> value
        is Number -> value.toLong()
        is String -> value.toLongOrNull() ?: 0L
        else -> 0L
    }

    private fun unsignedInteger(value: Any): ULong = when (value) {
        is UByte -> value.toULong()
        is UShort -> value.toULong()
        is UInt -> value.toULong()
        is ULong -> value
        is Byte -> value.toULong()
        is Short -> value.toULong()
        is Int -> value.toULong()
        is Long -> value.toULong()
        is Number -> value.toLong().toULong()
        is String -> value.toULongOrNull() ?: 0uL
        else -> 0uL
    }
}

/**
 * A core clock call, evaluated the same way the generated code renders it: a
 * system clock, a monotonic counter, or the ISO 8601 helpers the app carries.
 */
private fun NexaDevStateStore.evaluateTimeCall(
    call: JSONObject?,
    locals: Map<String, Any>,
    scope: String,
): Any {
    val method = call?.optString("method") ?: return JSONObject.NULL
    val arguments = call.optJSONArray("arguments") ?: JSONArray()
    val first = evaluate(arguments.opt(0), locals, scope)
    return when (method) {
        "Now" -> System.currentTimeMillis()
        "Monotonic" -> System.nanoTime()
        "Elapsed" -> System.nanoTime() - ((first as? Number)?.toLong() ?: 0L)
        "ElapsedSeconds" -> (System.nanoTime() - ((first as? Number)?.toLong() ?: 0L)).toDouble() / 1_000_000_000.0
        // A synchronous evaluator cannot suspend. The async path handles a real
        // sleep; here the request is reported and evaluation moves on rather than
        // blocking the thread it runs on.
        "Sleep" -> JSONObject.NULL
        "Iso8601" -> (first as? Number)?.toLong()?.let { nexaDevIso8601(it) } ?: JSONObject.NULL
        "Iso8601ToMillis" -> (first as? String)?.let { nexaDevIso8601ToMillis(it) } ?: JSONObject.NULL
        "StartOfDay" -> (first as? Number)?.toLong()?.let { nexaDevStartOfDay(it) } ?: JSONObject.NULL
        "AddCalendarDays" -> {
            val timestamp = (arguments.opt(0) as? Number)?.toLong()
            val days = (arguments.opt(1) as? Number)?.toInt()
            if (timestamp != null && days != null) nexaDevAddCalendarDays(timestamp, days)
            else JSONObject.NULL
        }
        "LocalizedDate" -> (first as? Number)?.toLong()?.let(::nexaDevLocalizedDate) ?: JSONObject.NULL
        "LocalizedLongDate" -> {
            val timestamp = (arguments.opt(0) as? Number)?.toLong()
            val locale = arguments.opt(1) as? String
            if (timestamp != null && locale != null) nexaDevLocalizedLongDate(timestamp, locale)
            else JSONObject.NULL
        }
        "LocalizedTime" -> (first as? Number)?.toLong()?.let(::nexaDevLocalizedTime) ?: JSONObject.NULL
        "LocalizedDateTime" -> (first as? Number)?.toLong()?.let(::nexaDevLocalizedDateTime) ?: JSONObject.NULL
        "Format" -> {
            val timestamp = (arguments.opt(0) as? Number)?.toLong()
            val pattern = arguments.opt(1) as? String
            if (timestamp != null && pattern != null) nexaDevFormatDate(timestamp, pattern)
            else JSONObject.NULL
        }
        "FormatDuration" -> (first as? Number)?.toDouble()?.let(::nexaDevFormatDuration) ?: JSONObject.NULL
        else -> JSONObject.NULL
    }
}

private fun nexaDevStartOfDay(milliseconds: Long): Long =
    java.util.Calendar.getInstance().apply {
        timeInMillis = milliseconds
        set(java.util.Calendar.HOUR_OF_DAY, 0)
        set(java.util.Calendar.MINUTE, 0)
        set(java.util.Calendar.SECOND, 0)
        set(java.util.Calendar.MILLISECOND, 0)
    }.timeInMillis

private fun nexaDevAddCalendarDays(milliseconds: Long, days: Int): Long =
    java.util.Calendar.getInstance().apply {
        timeInMillis = milliseconds
        add(java.util.Calendar.DAY_OF_MONTH, days)
    }.timeInMillis

private fun nexaDevLocalizedDate(milliseconds: Long): String =
    java.text.DateFormat.getDateInstance(java.text.DateFormat.SHORT).format(java.util.Date(milliseconds))

private val nexaDevLongDateFormatters = ThreadLocal.withInitial { HashMap<String, java.text.DateFormat>() }

private fun nexaDevLocalizedLongDate(milliseconds: Long, languageCode: String): String {
    val locale = java.util.Locale.forLanguageTag(languageCode.replace('_', '-'))
    val timeZone = java.util.TimeZone.getDefault()
    val key = "${locale.toLanguageTag()}|${timeZone.id}"
    val formatters = nexaDevLongDateFormatters.get()!!
    val formatter = formatters[key] ?: java.text.DateFormat.getDateInstance(java.text.DateFormat.LONG, locale).apply {
        this.timeZone = timeZone
    }.also {
        if (formatters.size >= 16) formatters.clear()
        formatters[key] = it
    }
    return formatter.format(java.util.Date(milliseconds))
}

private fun nexaDevLocalizedTime(milliseconds: Long): String =
    java.text.DateFormat.getTimeInstance(java.text.DateFormat.SHORT).format(java.util.Date(milliseconds))

private fun nexaDevLocalizedDateTime(milliseconds: Long): String =
    java.text.DateFormat.getDateTimeInstance(
        java.text.DateFormat.SHORT,
        java.text.DateFormat.SHORT,
    ).format(java.util.Date(milliseconds))

private fun nexaDevFormatDuration(seconds: Double): String {
    val wholeSeconds = if (seconds.isFinite() && seconds > 0.0) kotlin.math.floor(seconds).toLong() else 0L
    val minutes = wholeSeconds / 60L
    val remainder = wholeSeconds % 60L
    return "${minutes.toString().padStart(2, '0')}:${remainder.toString().padStart(2, '0')}"
}

/** Mirrors generated `Time.format` and keeps formatter allocation out of hot-reload renders. */
private val nexaDevDateFormatters = ThreadLocal.withInitial { HashMap<String, java.text.SimpleDateFormat>() }

private fun nexaDevFormatDate(milliseconds: Long, pattern: String): String {
    val locale = java.util.Locale.getDefault()
    val timeZone = java.util.TimeZone.getDefault()
    val key = "${locale.toLanguageTag()}|${timeZone.id}|$pattern"
    val formatters = nexaDevDateFormatters.get()!!
    val formatter = formatters[key] ?: java.text.SimpleDateFormat(pattern, locale).apply {
        this.timeZone = timeZone
    }.also {
        if (formatters.size >= 32) formatters.clear()
        formatters[key] = it
    }
    return formatter.format(java.util.Date(milliseconds))
}

/**
 * The ISO 8601 layout the generated code implements, kept in one place so the
 * two cannot drift.
 */
private const val NEXA_DEV_EPOCH_DAYS = 719_468L
private const val NEXA_DEV_DAYS_IN_400_YEARS = 146_097L

private fun nexaDevIso8601(milliseconds: Long): String {
    var days = Math.floorDiv(milliseconds, 86_400_000L)
    var remainder = Math.floorMod(milliseconds, 86_400_000L)
    if (remainder < 0) {
        remainder += 86_400_000L
        days -= 1
    }
    val (year, month, day) = nexaDevCivilDate(days)
    val hour = remainder / 3_600_000L
    remainder %= 3_600_000L
    val minute = remainder / 60_000L
    remainder %= 60_000L
    val second = remainder / 1000L
    val millisecond = remainder % 1000L
    return String.format(
        java.util.Locale.ROOT,
        "%04d-%02d-%02dT%02d:%02d:%02d.%03dZ",
        year,
        month,
        day,
        hour,
        minute,
        second,
        millisecond,
    )
}

private fun nexaDevIso8601ToMillis(text: String): Any {
    if (text.length != 20 && text.length != 24) {
        return JSONObject.NULL
    }
    if (text[4] != '-' || text[7] != '-' || text[10] != 'T' ||
        text[13] != ':' || text[16] != ':' || text[text.length - 1] != 'Z'
    ) {
        return JSONObject.NULL
    }
    if (text.length == 24 && text[19] != '.') {
        return JSONObject.NULL
    }
    // Digit runs in layout order. A run is read left to right, so its first
    // digit is the most significant one.
    val runs = listOf(0..3, 5..6, 8..9, 11..12, 14..15, 17..18)
    val values = LongArray(runs.size + 1)
    for (index in runs.indices) {
        val value = nexaDevDigits(text, runs[index]) ?: return JSONObject.NULL
        values[index] = value
    }
    if (text.length == 24) {
        values[6] = nexaDevDigits(text, 20..22) ?: return JSONObject.NULL
    }
    val year = values[0]
    val month = values[1]
    val day = values[2]
    val hour = values[3]
    val minute = values[4]
    val second = values[5]
    if (month < 1 || month > 12 || day < 1) {
        return JSONObject.NULL
    }
    if (day > nexaDevMonthLength(year, month)) {
        return JSONObject.NULL
    }
    if (hour >= 24 || minute >= 60 || second > 60) {
        return JSONObject.NULL
    }
    val millisecond = if (values.size > 6) values[6] else 0L
    if (millisecond >= 1000) {
        return JSONObject.NULL
    }
    val days = nexaDevDaysFromCivil(year, month, day)
    return (((days * 24 + hour) * 60 + minute) * 60 + second) * 1000 + millisecond
}

private fun nexaDevCivilDate(daysSinceEpoch: Long): Triple<Long, Long, Long> {
    val shifted = daysSinceEpoch + NEXA_DEV_EPOCH_DAYS
    val era = if (shifted >= 0) shifted / NEXA_DEV_DAYS_IN_400_YEARS
    else (shifted - (NEXA_DEV_DAYS_IN_400_YEARS - 1)) / NEXA_DEV_DAYS_IN_400_YEARS
    val dayOfEra = shifted - era * NEXA_DEV_DAYS_IN_400_YEARS
    val yearOfEra = (dayOfEra - dayOfEra / 1460 + dayOfEra / 36524 - dayOfEra / 146096) / 365
    val year = yearOfEra + era * 400
    val dayOfYear = dayOfEra - (365 * yearOfEra + yearOfEra / 4 - yearOfEra / 100)
    val monthIndex = (5 * dayOfYear + 2) / 153
    val day = dayOfYear - (153 * monthIndex + 2) / 5 + 1
    val month = monthIndex + if (monthIndex < 10) 3 else -9
    return Triple(if (month <= 2) year + 1 else year, month, day)
}

private fun nexaDevDaysFromCivil(year: Long, month: Long, day: Long): Long {
    val adjustedYear = year - if (month <= 2) 1 else 0
    val era = if (adjustedYear >= 0) adjustedYear / 400 else (adjustedYear - 399) / 400
    val yearOfEra = adjustedYear - era * 400
    val monthIndex = if (month > 2) month - 3 else month + 9
    val dayOfYear = (153 * monthIndex + 2) / 5 + day - 1
    val dayOfEra = yearOfEra * 365 + yearOfEra / 4 - yearOfEra / 100 + dayOfYear
    return era * NEXA_DEV_DAYS_IN_400_YEARS + dayOfEra - NEXA_DEV_EPOCH_DAYS
}

/** A run of ASCII digits as a number, or null when anything else is in it. */
private fun nexaDevDigits(text: String, range: IntRange): Long? {
    var value = 0L
    for (index in range) {
        val digit = text[index]
        if (digit < '0' || digit > '9') {
            return null
        }
        value = value * 10 + (digit - '0').toLong()
    }
    return value
}

/**
 * The number of days in a proleptic Gregorian month. February is the only one that
 * depends on the year, and 31 February has to be rejected rather than rolled
 * forward into March.
 */
fun nexaDevMonthLength(year: Long, month: Long): Long {
    if (month == 2L) {
        val leap = year % 4L == 0L && (year % 100L != 0L || year % 400L == 0L)
        return if (leap) 29L else 28L
    }
    if (month == 4L || month == 6L || month == 9L || month == 11L) {
        return 30L
    }
    return 31L
}
