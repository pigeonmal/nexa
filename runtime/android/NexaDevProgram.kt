package __NEXA_PACKAGE__

import org.json.JSONArray
import org.json.JSONObject
import androidx.compose.ui.graphics.toArgb

/**
 * Immutable Android DevRuntime expression program.
 *
 * The wire uses versioned MessagePack. Function expressions compile into
 * immutable evaluator records once; unsupported operations keep the existing
 * compatibility evaluator until their typed opcode is added.
 */
internal sealed interface NexaDevExpressionProgram {
    fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any
}

/** Native immutable value tree shared by declarations, resources, and the
 * compiled expression cache; retained records do not keep JSON containers. */
__NEXA_DEV_VALUE_SCHEMA_KOTLIN__

internal fun decodeNexaDevValue(value: Any?): NexaDevValue = when (value) {
    null, JSONObject.NULL -> NexaDevValue.Null
    is Boolean -> NexaDevValue.BooleanValue(value)
    is String -> NexaDevValue.StringValue(value)
    is ULong -> NexaDevValue.UnsignedValue(value)
    is Number -> if (value is Float || value is Double) {
        NexaDevValue.DecimalValue(value.toDouble())
    } else {
        NexaDevValue.IntegerValue(value.toLong())
    }
    is JSONArray -> NexaDevValue.ArrayValue(
        List(value.length()) { index -> decodeNexaDevValue(value.opt(index)) },
    )
    is JSONObject -> {
        val fields = LinkedHashMap<String, NexaDevValue>(value.length())
        val keys = value.keys()
        while (keys.hasNext()) {
            val key = keys.next()
            fields[key] = decodeNexaDevValue(value.opt(key))
        }
        NexaDevValue.ObjectValue(fields)
    }
    is List<*> -> NexaDevValue.ArrayValue(value.map(::decodeNexaDevValue))
    is Map<*, *> -> NexaDevValue.ObjectValue(value.entries.mapNotNull { (key, entry) ->
        (key as? String)?.let { it to decodeNexaDevValue(entry) }
    }.toMap())
    else -> NexaDevValue.Null
}

internal fun NexaDevValue.toWireValue(): Any = when (this) {
    NexaDevValue.Null -> JSONObject.NULL
    is NexaDevValue.BooleanValue -> value
    is NexaDevValue.IntegerValue -> value
    is NexaDevValue.UnsignedValue -> if (value <= Long.MAX_VALUE.toULong()) value.toLong() else value.toDouble()
    is NexaDevValue.DecimalValue -> value
    is NexaDevValue.StringValue -> value
    is NexaDevValue.ArrayValue -> JSONArray().also { array ->
        values.forEach { array.put(it.toWireValue()) }
    }
    is NexaDevValue.ObjectValue -> JSONObject().also { objectValue ->
        values.forEach { (key, child) -> objectValue.put(key, child.toWireValue()) }
    }
}

internal val NexaDevValue.objectValue: Map<String, NexaDevValue>?
    get() = (this as? NexaDevValue.ObjectValue)?.values

internal val NexaDevValue.arrayValue: List<NexaDevValue>?
    get() = (this as? NexaDevValue.ArrayValue)?.values

internal val NexaDevValue.stringValue: String?
    get() = (this as? NexaDevValue.StringValue)?.value

internal val NexaDevValue.booleanValue: Boolean?
    get() = (this as? NexaDevValue.BooleanValue)?.value

internal val NexaDevValue.integerValue: Long?
    get() = when (this) {
        is NexaDevValue.IntegerValue -> value
        is NexaDevValue.UnsignedValue -> value.takeIf { it <= Long.MAX_VALUE.toULong() }?.toLong()
        else -> null
    }

/** A statically tagged node, expression, or action with an immutable payload. */
internal data class NexaDevTaggedRecord<Tag>(
    val tag: Tag,
    val wireName: String,
    val payload: NexaDevValue,
    val isUnit: Boolean,
) {
    val wireValue: NexaDevValue
        get() = if (isUnit) NexaDevValue.StringValue(wireName)
        else NexaDevValue.ObjectValue(mapOf(wireName to payload))

    companion object {
        fun node(value: NexaDevValue): NexaDevNodeRecord = decode(value) { NexaDevNodeTag.decode(it) }
        fun expression(value: NexaDevValue): NexaDevExpressionRecord = decode(value) { NexaDevExprDispatchKind.decode(it) }
        fun action(value: NexaDevValue): NexaDevActionRecord = decode(value) { NexaDevActionDispatchKind.decode(it) }

        private fun <Tag> decode(
            value: NexaDevValue,
            resolve: (String) -> Tag?,
        ): NexaDevTaggedRecord<Tag> {
            if (value is NexaDevValue.StringValue) {
                val tag = resolve(value.value) ?: error("Unknown Dev IR variant: ${value.value}")
                return NexaDevTaggedRecord(tag, value.value, NexaDevValue.Null, isUnit = true)
            }
            val fields = value.objectValue ?: error("Dev IR variant must be a tagged record")
            require(fields.size == 1) { "Dev IR tagged record must contain exactly one variant" }
            val (wireName, payload) = fields.entries.single()
            val tag = resolve(wireName) ?: error("Unknown Dev IR variant: $wireName")
            return NexaDevTaggedRecord(tag, wireName, payload, isUnit = false)
        }
    }
}

internal typealias NexaDevNodeRecord = NexaDevTaggedRecord<NexaDevNodeTag>
internal typealias NexaDevExpressionRecord = NexaDevTaggedRecord<NexaDevExprDispatchKind>
internal typealias NexaDevActionRecord = NexaDevTaggedRecord<NexaDevActionDispatchKind>

private class NexaDevRawExpression(val operand: NexaDevValue) : NexaDevExpressionProgram {
    private val nativeOperand by lazy(LazyThreadSafetyMode.PUBLICATION) { operand.toWireValue() }

    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any =
        store.evaluateLegacy(nativeOperand, locals, scope)
}

private class NexaDevConstantExpression(val value: NexaDevValue) : NexaDevExpressionProgram {
    private val nativeValue by lazy(LazyThreadSafetyMode.PUBLICATION) { value.toWireValue() }

    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any = nativeValue
}

private data class NexaDevStateExpression(
    val name: String,
    val animated: Boolean,
    val slot: Int? = null,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        if (slot != null && locals is NexaDevProgramLocals) return locals.read(slot)
        return store.evaluateProgramState(name, animated, locals, scope)
    }
}

private data class NexaDevLocalExpression(
    val name: String,
    val slot: Int? = null,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        if (slot != null && locals is NexaDevProgramLocals) return locals.read(slot)
        return locals[name] ?: JSONObject.NULL
    }
}

private data class NexaDevLocatedExpression(
    val fields: NexaDevValue.ObjectValue,
    val expression: NexaDevExpressionProgram,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any =
        store.evaluateProgramLocated(fields.toWireValue() as JSONObject, expression, locals, scope)
}

private data class NexaDevMemberExpression(
    val base: NexaDevExpressionProgram,
    val name: String,
    val optional: Boolean,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any =
        store.evaluateProgramMember(base.evaluate(store, locals, scope), name, optional)
}

private data class NexaDevArithmeticExpression(
    val operation: String,
    val left: NexaDevExpressionProgram,
    val right: NexaDevExpressionProgram,
    val type: String,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any =
        store.evaluateProgramArithmetic(
            operation,
            left.evaluate(store, locals, scope),
            right.evaluate(store, locals, scope),
            type,
        )
}

private data class NexaDevBinaryExpression(
    val operation: String,
    val left: NexaDevExpressionProgram,
    val right: NexaDevExpressionProgram,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any =
        store.compare(operation, left.evaluate(store, locals, scope), right.evaluate(store, locals, scope))
}

private data class NexaDevConditionalExpression(
    val condition: NexaDevExpressionProgram,
    val thenValue: NexaDevExpressionProgram,
    val elseValue: NexaDevExpressionProgram,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any =
        if (store.truthy(condition.evaluate(store, locals, scope))) {
            thenValue.evaluate(store, locals, scope)
        } else {
            elseValue.evaluate(store, locals, scope)
        }
}

private data class NexaDevSelectionExpression(
    val selector: NexaDevExpressionProgram,
    val cases: List<Pair<NexaDevExpressionProgram, NexaDevExpressionProgram>>,
    val fallback: NexaDevExpressionProgram?,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        val selected = selector.evaluate(store, locals, scope)
        for ((candidateProgram, resultProgram) in cases) {
            if (store.compare(
                    NexaDevBinaryOperationKind.EQUAL,
                    selected,
                    candidateProgram.evaluate(store, locals, scope),
                )
            ) {
                return resultProgram.evaluate(store, locals, scope)
            }
        }
        return fallback?.evaluate(store, locals, scope) ?: JSONObject.NULL
    }
}

private data class NexaDevAddExpression(
    val left: NexaDevExpressionProgram,
    val right: NexaDevExpressionProgram,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        val leftValue = left.evaluate(store, locals, scope)
        val rightValue = right.evaluate(store, locals, scope)
        if (leftValue is String || rightValue is String) {
            return store.stringify(leftValue) + store.stringify(rightValue)
        }
        val sum = store.number(leftValue) + store.number(rightValue)
        return if (sum == sum.toLong().toDouble()) sum.toLong() else sum
    }
}

private data class NexaDevNotExpression(val expression: NexaDevExpressionProgram) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any =
        !store.truthy(expression.evaluate(store, locals, scope))
}

private data class NexaDevIndexExpression(
    val collection: NexaDevExpressionProgram,
    val index: NexaDevExpressionProgram,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        val source = collection.evaluate(store, locals, scope)
        val position = index.evaluate(store, locals, scope)
        return when (source) {
            is List<*> -> source.getOrNull((position as? Number)?.toInt() ?: -1) ?: JSONObject.NULL
            is Map<*, *> -> source[store.stringify(position)] ?: JSONObject.NULL
            else -> JSONObject.NULL
        }
    }
}

private data class NexaDevCollectionLiteralExpression(
    val elements: List<NexaDevExpressionProgram>,
    val isSet: Boolean,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        val values = ArrayList<Any>(elements.size)
        for (element in elements) values += element.evaluate(store, locals, scope)
        return if (isSet) values.toSet() else values
    }
}

private data class NexaDevMapLiteralExpression(
    val entries: List<Pair<NexaDevExpressionProgram, NexaDevExpressionProgram>>,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        val values = LinkedHashMap<String, Any>(entries.size)
        for ((key, value) in entries) {
            values[store.stringify(key.evaluate(store, locals, scope))] = value.evaluate(store, locals, scope)
        }
        return values
    }
}

private data class NexaDevTupleExpression(
    val elements: List<NexaDevExpressionProgram>,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any =
        elements.map { it.evaluate(store, locals, scope) }
}

private class NexaDevStructExpression(
    val shape: NexaDevStructShape,
    val arguments: List<NexaDevExpressionProgram>,
) : NexaDevExpressionProgram {
    private val argumentBuffer = Array(arguments.size) { JSONObject.NULL }

    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        for (index in arguments.indices) {
            argumentBuffer[index] = arguments[index].evaluate(store, locals, scope)
        }
        return NexaDevStructValue(shape, argumentBuffer)
    }
}

private class NexaDevCallExpression(
    val name: String,
    val rawCall: NexaDevValue.ObjectValue,
    val arguments: List<NexaDevExpressionProgram>,
) : NexaDevExpressionProgram {
    private val argumentBuffer = Array(arguments.size) { JSONObject.NULL }

    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        if (arguments.isEmpty()) return store.invokeProgramFunction0(name, rawCall, locals, scope)
        if (arguments.size == 1) {
            return store.invokeProgramFunction1(
                name,
                arguments[0].evaluate(store, locals, scope),
                rawCall,
                locals,
                scope,
            )
        }
        for (index in arguments.indices) {
            argumentBuffer[index] = arguments[index].evaluate(store, locals, scope)
        }
        return store.invokeProgramFunction(name, argumentBuffer, rawCall, locals, scope)
    }
}

private data class NexaDevMapExpression(
    val collection: NexaDevExpressionProgram,
    val slots: Map<String, Int>,
    val slotCount: Int,
    val body: NexaDevExpressionProgram,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any {
        val source = collection.evaluate(store, locals, scope)
        val items = when (source) {
            is List<*> -> source
            is Set<*> -> source.toList()
            else -> emptyList<Any?>()
        }
        val closureLocals = NexaDevProgramLocals(locals, slots, slotCount)
        val result = ArrayList<Any>(items.size)
        for (item in items) {
            if (slotCount != 0) {
                closureLocals.bind(0, item ?: JSONObject.NULL)
            }
            result += body.evaluate(store, closureLocals, scope)
        }
        return result
    }
}

internal class NexaDevFunctionProgram private constructor(
    val parameters: List<String>,
    val slots: Map<String, Int>,
    val slotCount: Int,
    val locals: List<Pair<Int, NexaDevExpressionProgram>>,
    private val body: NexaDevExpressionProgram?,
    private val actionBody: NexaDevFunctionActionBody?,
) {
    private val bindings = NexaDevProgramLocals(emptyMap(), slots, slotCount)

    fun invoke(
        store: NexaDevStateStore,
        arguments: Array<Any>,
        parent: Map<String, Any>,
        scope: String,
    ): Any {
        if (arguments.size != parameters.size) return JSONObject.NULL
        bindings.parent = parent
        for (index in parameters.indices) bindings.bind(index, arguments[index])
        return executeBound(store, scope)
    }

    fun invoke0(store: NexaDevStateStore, parent: Map<String, Any>, scope: String): Any {
        if (parameters.isNotEmpty()) return JSONObject.NULL
        return execute(store, parent, scope)
    }

    fun invoke1(store: NexaDevStateStore, argument: Any, parent: Map<String, Any>, scope: String): Any {
        if (parameters.size != 1) return JSONObject.NULL
        bindings.parent = parent
        bindings.bind(0, argument)
        return executeBound(store, scope)
    }

    private fun execute(store: NexaDevStateStore, parent: Map<String, Any>, scope: String): Any {
        bindings.parent = parent
        return executeBound(store, scope)
    }

    private fun executeBound(store: NexaDevStateStore, scope: String): Any = try {
        for ((slot, initializer) in locals) {
            bindings.bind(slot, initializer.evaluate(store, bindings, scope))
        }
        body?.let { return it.evaluate(store, bindings, scope) }
        actionBody?.execute(store, bindings, scope) ?: JSONObject.NULL
    } finally {
        bindings.parent = emptyMap()
    }

    companion object {
        fun compile(
            declaration: JSONObject,
            typedBody: NexaDevFunctionBody? = null,
        ): NexaDevFunctionProgram? {
            if (declaration.optBoolean("is_async") || declaration.optBoolean("is_throwing")) return null
            val parameters = declaration.optJSONArray("parameters") ?: JSONArray()
            val parameterNames = ArrayList<String>(parameters.length())
            val slots = LinkedHashMap<String, Int>(parameters.length())
            for (index in 0 until parameters.length()) {
                val name = parameters.optJSONObject(index)?.optString("name") ?: return null
                if (name.isEmpty()) return null
                slots[name] = index
                parameterNames += name
            }
            val actionBodyJson = declaration.optJSONArray("body_actions")
            val typedActions = typedBody?.actions
            if (typedActions != null) {
                if (!collectFunctionActionSlots(typedActions, slots)) return null
            } else if (actionBodyJson != null && !collectFunctionActionSlots(actionBodyJson, slots)) {
                return null
            }
            val declarations = declaration.optJSONArray("locals") ?: JSONArray()
            val localNames = ArrayList<String>(declarations.length())
            for (index in 0 until declarations.length()) {
                val local = declarations.optJSONObject(index) ?: return null
                val name = local.optString("name")
                if (name.isEmpty()) return null
                if (!slots.containsKey(name)) slots[name] = slots.size
                localNames += name
            }
            val locals = ArrayList<Pair<Int, NexaDevExpressionProgram>>(declarations.length())
            for (index in 0 until declarations.length()) {
                val local = declarations.optJSONObject(index) ?: return null
                val name = localNames[index]
                val initial = compileNexaDevExpression(local.opt("initial"), slots) ?: return null
                locals += (slots[name] ?: return null) to initial
            }
            val body = if (actionBodyJson == null && typedActions == null) {
                val compiled = typedBody?.let { compileNexaDevExpression(it.expression.wireValue, slots) }
                    ?: compileNexaDevExpression(declaration.opt("body"), slots)
                compiled ?: return null
            } else {
                null
            }
            val actionBody = when {
                typedActions != null -> NexaDevFunctionActionBody.compile(typedActions, slots) ?: return null
                actionBodyJson != null -> NexaDevFunctionActionBody.compile(actionBodyJson, slots) ?: return null
                else -> null
            }
            return NexaDevFunctionProgram(parameterNames, slots, slots.size, locals, body, actionBody)
        }
    }
}

/** Predecoded synchronous function statements used by hot numeric functions. */
private sealed interface NexaDevFunctionInstruction {
    fun execute(store: NexaDevStateStore, locals: NexaDevProgramLocals, scope: String): Any?
}

private data class NexaDevFunctionLetInstruction(
    val slot: Int,
    val value: NexaDevExpressionProgram,
) : NexaDevFunctionInstruction {
    override fun execute(store: NexaDevStateStore, locals: NexaDevProgramLocals, scope: String): Any? {
        locals.bind(slot, value.evaluate(store, locals, scope))
        return null
    }
}

private data class NexaDevFunctionReturnInstruction(
    val value: NexaDevExpressionProgram,
) : NexaDevFunctionInstruction {
    override fun execute(store: NexaDevStateStore, locals: NexaDevProgramLocals, scope: String): Any =
        value.evaluate(store, locals, scope)
}

private data class NexaDevFunctionAssignInstruction(
    val name: String,
    val value: NexaDevExpressionProgram,
) : NexaDevFunctionInstruction {
    override fun execute(store: NexaDevStateStore, locals: NexaDevProgramLocals, scope: String): Any? {
        store.setState(name, value.evaluate(store, locals, scope), scope)
        return null
    }
}

private data class NexaDevFunctionExpressionInstruction(
    val expression: NexaDevExpressionProgram,
) : NexaDevFunctionInstruction {
    override fun execute(store: NexaDevStateStore, locals: NexaDevProgramLocals, scope: String): Any? {
        expression.evaluate(store, locals, scope)
        return null
    }
}

private data class NexaDevFunctionIfInstruction(
    val condition: NexaDevExpressionProgram,
    val thenBody: NexaDevFunctionActionBody,
    val elseBody: NexaDevFunctionActionBody?,
) : NexaDevFunctionInstruction {
    override fun execute(store: NexaDevStateStore, locals: NexaDevProgramLocals, scope: String): Any? {
        val selected = if (store.truthy(condition.evaluate(store, locals, scope))) thenBody else elseBody
        return selected?.execute(store, locals, scope)
    }
}

private class NexaDevFunctionActionBody private constructor(
    private val instructions: List<NexaDevFunctionInstruction>,
) {
    fun execute(store: NexaDevStateStore, locals: NexaDevProgramLocals, scope: String): Any? {
        for (instruction in instructions) {
            val result = instruction.execute(store, locals, scope)
            if (result != null) return result
        }
        return null
    }

    companion object {
        fun compile(actions: List<NexaDevActionRecord>, slots: Map<String, Int>): NexaDevFunctionActionBody? {
            val instructions = ArrayList<NexaDevFunctionInstruction>(actions.size)
            for (action in actions) {
                val fields = action.payload.objectValue.orEmpty()
                val instruction = when (action.tag) {
                    NexaDevActionDispatchKind.LET -> {
                        val name = fields["name"]?.stringValue ?: return null
                        val slot = slots[name] ?: return null
                        val value = fields["value"]?.let { compileNexaDevExpression(it, slots) } ?: return null
                        NexaDevFunctionLetInstruction(slot, value)
                    }
                    NexaDevActionDispatchKind.RETURN -> {
                        val value = fields["value"]?.let { compileNexaDevExpression(it, slots) } ?: return null
                        NexaDevFunctionReturnInstruction(value)
                    }
                    NexaDevActionDispatchKind.ASSIGN -> {
                        val name = fields["name"]?.stringValue?.takeIf(String::isNotEmpty) ?: return null
                        val value = fields["value"]?.let { compileNexaDevExpression(it, slots) } ?: return null
                        NexaDevFunctionAssignInstruction(name, value)
                    }
                    NexaDevActionDispatchKind.EXPRESSION -> {
                        NexaDevFunctionExpressionInstruction(compileNexaDevExpression(action.payload, slots) ?: return null)
                    }
                    NexaDevActionDispatchKind.IF -> {
                        val condition = fields["condition"]?.let { compileNexaDevExpression(it, slots) } ?: return null
                        val thenActions = decodeFunctionActions(fields["then_branch"] ?: NexaDevValue.ArrayValue(emptyList())) ?: return null
                        val thenBody = compile(thenActions, slots) ?: return null
                        val elseValue = fields["else_branch"]
                        val elseBody = if (elseValue == null || elseValue == NexaDevValue.Null) null else {
                            val elseActions = decodeFunctionActions(elseValue) ?: return null
                            compile(elseActions, slots) ?: return null
                        }
                        NexaDevFunctionIfInstruction(condition, thenBody, elseBody)
                    }
                    else -> return null
                }
                instructions += instruction
            }
            return NexaDevFunctionActionBody(instructions)
        }

        fun compile(actions: JSONArray, slots: Map<String, Int>): NexaDevFunctionActionBody? {
            val instructions = ArrayList<NexaDevFunctionInstruction>(actions.length())
            for (index in 0 until actions.length()) {
                val action = actions.optJSONObject(index) ?: return null
                val iterator = action.keys()
                if (!iterator.hasNext()) return null
                val wireKind = iterator.next()
                val kind = NexaDevActionDispatchKind.decode(wireKind) ?: return null
                val fields = action.optJSONObject(wireKind)
                val instruction = when (kind) {
                    NexaDevActionDispatchKind.LET -> {
                        val binding = fields ?: return null
                        val slot = slots[binding.optString("name")] ?: return null
                        val value = compileNexaDevExpression(binding.opt("value"), slots) ?: return null
                        NexaDevFunctionLetInstruction(slot, value)
                    }
                    NexaDevActionDispatchKind.RETURN -> {
                        val returned = fields ?: return null
                        val value = compileNexaDevExpression(returned.opt("value"), slots) ?: return null
                        NexaDevFunctionReturnInstruction(value)
                    }
                    NexaDevActionDispatchKind.ASSIGN -> {
                        val assignment = fields ?: return null
                        val name = assignment.optString("name").takeIf(String::isNotEmpty) ?: return null
                        val value = compileNexaDevExpression(assignment.opt("value"), slots) ?: return null
                        NexaDevFunctionAssignInstruction(name, value)
                    }
                    NexaDevActionDispatchKind.EXPRESSION -> {
                        val expression = compileNexaDevExpression(action.opt(wireKind), slots) ?: return null
                        NexaDevFunctionExpressionInstruction(expression)
                    }
                    NexaDevActionDispatchKind.IF -> {
                        val branch = fields ?: return null
                        val condition = compileNexaDevExpression(branch.opt("condition"), slots) ?: return null
                        val thenBody = compile(branch.optJSONArray("then_branch") ?: JSONArray(), slots) ?: return null
                        val elseActions = branch.optJSONArray("else_branch")
                        val elseBody = elseActions?.let { compile(it, slots) ?: return null }
                        NexaDevFunctionIfInstruction(condition, thenBody, elseBody)
                    }
                    NexaDevActionDispatchKind.NAVIGATION_PUSH,
                    NexaDevActionDispatchKind.NAVIGATION_BACK,
                    NexaDevActionDispatchKind.NAVIGATION_BACK_WITH_RESULT,
                    NexaDevActionDispatchKind.NAVIGATION_COMMAND,
                    NexaDevActionDispatchKind.NATIVE_PROPERTY_ASSIGN,
                    NexaDevActionDispatchKind.NATIVE_EVENT_SUBSCRIBE,
                    NexaDevActionDispatchKind.NETWORK_STATUS_SUBSCRIBE,
                    NexaDevActionDispatchKind.COLLECTION_MUTATION,
                    NexaDevActionDispatchKind.TASK_LAUNCH,
                    NexaDevActionDispatchKind.TASK_CANCEL,
                    NexaDevActionDispatchKind.WITH_ANIMATION,
                    NexaDevActionDispatchKind.FOR,
                    NexaDevActionDispatchKind.FOR_MAP,
                    NexaDevActionDispatchKind.WHILE,
                    NexaDevActionDispatchKind.TRY_CATCH,
                    NexaDevActionDispatchKind.BREAK,
                    NexaDevActionDispatchKind.CONTINUE -> return null
                }
                instructions += instruction
            }
            return NexaDevFunctionActionBody(instructions)
        }
    }
}

private fun collectFunctionActionSlots(actions: JSONArray, slots: MutableMap<String, Int>): Boolean {
    for (index in 0 until actions.length()) {
        val action = actions.optJSONObject(index) ?: return false
        val iterator = action.keys()
        if (!iterator.hasNext()) return false
        val wireKind = iterator.next()
        when (NexaDevActionDispatchKind.decode(wireKind) ?: return false) {
            NexaDevActionDispatchKind.LET -> {
                val binding = action.optJSONObject(wireKind) ?: return false
                val name = binding.optString("name").takeIf(String::isNotEmpty) ?: return false
                if (slots.containsKey(name)) return false
                slots[name] = slots.size
            }
            NexaDevActionDispatchKind.IF -> {
                val branch = action.optJSONObject(wireKind) ?: return false
                if (!collectFunctionActionSlots(branch.optJSONArray("then_branch") ?: JSONArray(), slots)) return false
                val elseBody = branch.optJSONArray("else_branch")
                if (elseBody != null && !collectFunctionActionSlots(elseBody, slots)) return false
            }
            NexaDevActionDispatchKind.EXPRESSION,
            NexaDevActionDispatchKind.NAVIGATION_PUSH,
            NexaDevActionDispatchKind.NAVIGATION_BACK,
            NexaDevActionDispatchKind.NAVIGATION_BACK_WITH_RESULT,
            NexaDevActionDispatchKind.NAVIGATION_COMMAND,
            NexaDevActionDispatchKind.RETURN,
            NexaDevActionDispatchKind.ASSIGN,
            NexaDevActionDispatchKind.NATIVE_PROPERTY_ASSIGN,
            NexaDevActionDispatchKind.NATIVE_EVENT_SUBSCRIBE,
            NexaDevActionDispatchKind.NETWORK_STATUS_SUBSCRIBE,
            NexaDevActionDispatchKind.COLLECTION_MUTATION,
            NexaDevActionDispatchKind.TASK_LAUNCH,
            NexaDevActionDispatchKind.TASK_CANCEL,
            NexaDevActionDispatchKind.WITH_ANIMATION,
            NexaDevActionDispatchKind.FOR,
            NexaDevActionDispatchKind.FOR_MAP,
            NexaDevActionDispatchKind.WHILE,
            NexaDevActionDispatchKind.TRY_CATCH,
            NexaDevActionDispatchKind.BREAK,
            NexaDevActionDispatchKind.CONTINUE -> Unit
        }
    }
    return true
}

private fun decodeFunctionActions(value: NexaDevValue): List<NexaDevActionRecord>? {
    val values = value.arrayValue ?: return null
    val result = ArrayList<NexaDevActionRecord>(values.size)
    for (record in values) result += NexaDevTaggedRecord.action(record)
    return result
}

private fun collectFunctionActionSlots(actions: List<NexaDevActionRecord>, slots: MutableMap<String, Int>): Boolean {
    for (action in actions) {
        val fields = action.payload.objectValue.orEmpty()
        when (action.tag) {
            NexaDevActionDispatchKind.LET -> {
                val name = fields["name"]?.stringValue?.takeIf(String::isNotEmpty) ?: return false
                if (slots.containsKey(name)) return false
                slots[name] = slots.size
            }
            NexaDevActionDispatchKind.IF -> {
                val thenActions = decodeFunctionActions(fields["then_branch"] ?: NexaDevValue.ArrayValue(emptyList())) ?: return false
                if (!collectFunctionActionSlots(thenActions, slots)) return false
                val elseValue = fields["else_branch"]
                if (elseValue != null && elseValue != NexaDevValue.Null) {
                    val elseActions = decodeFunctionActions(elseValue) ?: return false
                    if (!collectFunctionActionSlots(elseActions, slots)) return false
                }
            }
            else -> Unit
        }
    }
    return true
}

/** Fixed-slot lexical frame for compiled functions; no per-call hash table. */
private class NexaDevProgramLocals(
    var parent: Map<String, Any>,
    private val slots: Map<String, Int>,
    size: Int,
) : AbstractMap<String, Any>() {
    private val slotValues = Array<Any>(size) { JSONObject.NULL }

    override fun get(key: String): Any? = slots[key]?.let(slotValues::get) ?: parent[key]

    override fun containsKey(key: String): Boolean = slots.containsKey(key) || parent.containsKey(key)

    override val entries: Set<Map.Entry<String, Any>>
        get() {
            val merged = LinkedHashMap(parent)
            for ((name, slot) in slots) merged[name] = slotValues[slot]
            return merged.entries
        }

    fun read(slot: Int): Any = slotValues[slot]

    fun bind(slot: Int, value: Any) {
        slotValues[slot] = value
    }
}

private class NexaDevStructShape(fields: List<String>) {
    val indexByName = fields.withIndex().associate { it.value to it.index }
}

private class NexaDevStructValue(
    private val shape: NexaDevStructShape,
    fieldValues: Array<Any>,
) : AbstractMap<String, Any>() {
    private val first = fieldValues.getOrNull(0)
    private val second = fieldValues.getOrNull(1)
    private val third = fieldValues.getOrNull(2)
    private val fourth = fieldValues.getOrNull(3)
    private val fifth = fieldValues.getOrNull(4)
    private val sixth = fieldValues.getOrNull(5)
    private val overflow = if (fieldValues.size > 6) fieldValues.copyOf() else null

    override val size: Int
        get() = shape.indexByName.size

    override fun get(key: String): Any? = shape.indexByName[key]?.let(::valueAt)

    override fun containsKey(key: String): Boolean = shape.indexByName.containsKey(key)

    override val entries: Set<Map.Entry<String, Any>>
        get() = shape.indexByName.entries.mapTo(LinkedHashSet()) { (name, index) ->
            java.util.AbstractMap.SimpleImmutableEntry(name, valueAt(index) ?: JSONObject.NULL)
        }

    private fun valueAt(index: Int): Any? = when (index) {
        0 -> first
        1 -> second
        2 -> third
        3 -> fourth
        4 -> fifth
        5 -> sixth
        else -> overflow?.getOrNull(index)
    }
}

/** Compiles the stable subset used by arithmetic, structs, and hot functions. */
private fun compileNexaDevExpression(
    raw: NexaDevValue,
    slots: Map<String, Int> = emptyMap(),
): NexaDevExpressionProgram? {
    val tagged = NexaDevTaggedRecord.expression(raw)
    val fields = tagged.payload.objectValue.orEmpty()
    fun child(value: NexaDevValue?): NexaDevExpressionProgram =
        value?.let { compileNexaDevExpression(it, slots) ?: NexaDevRawExpression(it) }
            ?: NexaDevConstantExpression(NexaDevValue.Null)
    return when (tagged.tag) {
        NexaDevExprDispatchKind.LOCATED -> {
            val expression = fields["expression"] ?: return null
            NexaDevLocatedExpression(tagged.payload as? NexaDevValue.ObjectValue ?: return null, child(expression))
        }
        NexaDevExprDispatchKind.STRING -> NexaDevConstantExpression(tagged.payload)
        NexaDevExprDispatchKind.ADAPTIVE_COLOR -> NexaDevConstantExpression(tagged.payload)
        NexaDevExprDispatchKind.ENUM_VALUE, NexaDevExprDispatchKind.PLUGIN_ENUM_VALUE ->
            NexaDevConstantExpression(NexaDevValue.StringValue(fields["case_name"]?.stringValue.orEmpty()))
        NexaDevExprDispatchKind.BOOL -> NexaDevConstantExpression(tagged.payload)
        NexaDevExprDispatchKind.NULL -> NexaDevConstantExpression(NexaDevValue.Null)
        NexaDevExprDispatchKind.NUMBER -> {
            val rawNumber = fields["raw"]?.stringValue ?: return null
            val type = fields["ty"]?.stringValue ?: "Int32"
            NexaDevConstantExpression(decodeNexaDevValue(parseNexaDevNumber(rawNumber, type)))
        }
        NexaDevExprDispatchKind.STATE, NexaDevExprDispatchKind.ANIMATED_STATE,
        NexaDevExprDispatchKind.LOCAL -> {
            val name = tagged.payload.arrayValue?.firstOrNull()?.stringValue?.takeIf(String::isNotEmpty) ?: return null
            NexaDevStateExpression(name, tagged.tag == NexaDevExprDispatchKind.ANIMATED_STATE, slots[name])
        }
        NexaDevExprDispatchKind.MEMBER -> {
            val memberKind = fields["kind"]?.objectValue ?: return null
            if ("StructField" !in memberKind && "ClassField" !in memberKind) return null
            val name = fields["name"]?.stringValue?.takeIf(String::isNotEmpty) ?: return null
            NexaDevMemberExpression(child(fields["base"]), name, fields["optional"]?.booleanValue ?: false)
        }
        NexaDevExprDispatchKind.ARITHMETIC -> {
            val operation = fields["op"]?.stringValue ?: return null
            if (operation !in setOf(
                    NexaDevArithmeticOperationKind.SUBTRACT,
                    NexaDevArithmeticOperationKind.MULTIPLY,
                    NexaDevArithmeticOperationKind.DIVIDE,
                    NexaDevArithmeticOperationKind.REMAINDER,
                )
            ) return null
            NexaDevArithmeticExpression(
                operation,
                child(fields["left"]),
                child(fields["right"]),
                fields["ty"]?.stringValue ?: "Int32",
            )
        }
        NexaDevExprDispatchKind.BINARY -> {
            val operation = fields["op"]?.stringValue ?: return null
            if (operation !in setOf(
                    NexaDevBinaryOperationKind.AND,
                    NexaDevBinaryOperationKind.OR,
                    NexaDevBinaryOperationKind.CONTAINS,
                    NexaDevBinaryOperationKind.EQUAL,
                    NexaDevBinaryOperationKind.NOT_EQUAL,
                    NexaDevBinaryOperationKind.LESS,
                    NexaDevBinaryOperationKind.LESS_EQUAL,
                    NexaDevBinaryOperationKind.GREATER,
                    NexaDevBinaryOperationKind.GREATER_EQUAL,
                )
            ) return null
            NexaDevBinaryExpression(operation, child(fields["left"]), child(fields["right"]))
        }
        NexaDevExprDispatchKind.CONDITIONAL -> NexaDevConditionalExpression(
            child(fields["condition"]), child(fields["then_value"]), child(fields["else_value"]),
        )
        NexaDevExprDispatchKind.ARRAY, NexaDevExprDispatchKind.SET -> {
            val values = tagged.payload.arrayValue ?: return null
            NexaDevCollectionLiteralExpression(values.map(::child), tagged.tag == NexaDevExprDispatchKind.SET)
        }
        NexaDevExprDispatchKind.MAP -> {
            val values = tagged.payload.arrayValue ?: return null
            val entries = ArrayList<Pair<NexaDevExpressionProgram, NexaDevExpressionProgram>>(values.size)
            for (entry in values) {
                val pair = entry.arrayValue ?: return null
                if (pair.size != 2) return null
                entries += child(pair[0]) to child(pair[1])
            }
            NexaDevMapLiteralExpression(entries)
        }
        NexaDevExprDispatchKind.PAIR, NexaDevExprDispatchKind.TRIPLE -> {
            val values = tagged.payload.arrayValue ?: return null
            val expected = if (tagged.tag == NexaDevExprDispatchKind.PAIR) 2 else 3
            if (values.size != expected) return null
            NexaDevTupleExpression(values.map(::child))
        }
        NexaDevExprDispatchKind.SELECTION -> {
            val selector = fields["value"] ?: return null
            val rawCases = fields["cases"]?.arrayValue ?: emptyList()
            val cases = ArrayList<Pair<NexaDevExpressionProgram, NexaDevExpressionProgram>>(rawCases.size)
            for (rawCase in rawCases) {
                val selectionCase = rawCase.objectValue ?: return null
                val value = selectionCase["value"] ?: return null
                val result = selectionCase["result"] ?: return null
                cases += child(value) to child(result)
            }
            NexaDevSelectionExpression(child(selector), cases, fields["else_value"]?.let(::child))
        }
        NexaDevExprDispatchKind.ADD, NexaDevExprDispatchKind.CONCAT -> {
            val values = tagged.payload.arrayValue ?: return null
            if (values.size < 2) return null
            val left = child(values[0])
            val right = child(values[1])
            if (tagged.tag == NexaDevExprDispatchKind.CONCAT) {
                NexaDevConcatExpression(left, right)
            } else {
                NexaDevAddExpression(left, right)
            }
        }
        NexaDevExprDispatchKind.NEGATE -> {
            val type = fields["ty"]?.stringValue ?: "Int32"
            NexaDevArithmeticExpression(
                NexaDevArithmeticOperationKind.SUBTRACT,
                NexaDevConstantExpression(decodeNexaDevValue(parseNexaDevNumber("0", type))),
                child(fields["value"]),
                type,
            )
        }
        NexaDevExprDispatchKind.NOT -> NexaDevNotExpression(child(tagged.payload))
        NexaDevExprDispatchKind.INDEX -> NexaDevIndexExpression(
            child(fields["collection"]), child(fields["index"]),
        )
        NexaDevExprDispatchKind.CALL -> {
            val name = fields["name"]?.stringValue?.takeIf(String::isNotEmpty) ?: return null
            val rawArguments = fields["arguments"]?.arrayValue ?: emptyList()
            val arguments = ArrayList<NexaDevExpressionProgram>(rawArguments.size)
            for (argument in rawArguments) arguments += child(argument)
            if (fields["is_constructor"]?.booleanValue == true) {
                val typeFields = fields["return_type"]?.objectValue?.get("Struct")?.objectValue ?: return null
                val rawStructFields = typeFields["fields"]?.arrayValue ?: return null
                val structFields = ArrayList<String>(rawStructFields.size)
                for (field in rawStructFields) {
                    val fieldName = when (field) {
                        is NexaDevValue.ArrayValue -> field.values.firstOrNull()?.stringValue
                        is NexaDevValue.ObjectValue -> field.values["name"]?.stringValue
                        else -> null
                    }?.takeIf(String::isNotEmpty) ?: return null
                    structFields += fieldName
                }
                if (structFields.size != arguments.size) return null
                NexaDevStructExpression(NexaDevStructShape(structFields), arguments)
            } else {
                NexaDevCallExpression(name, tagged.payload as? NexaDevValue.ObjectValue ?: return null, arguments)
            }
        }
        NexaDevExprDispatchKind.COLLECTION_TRANSFORM -> {
            if (fields["operation"]?.stringValue != NexaDevCollectionTransformKind.MAP) return null
            val closureVariant = fields["closure"]?.objectValue ?: return null
            val closureFields = closureVariant[NexaDevExprKind.CLOSURE]?.objectValue ?: return null
            val parameterValues = closureFields["parameters"]?.arrayValue ?: emptyList()
            if (parameterValues.size > 1) return null
            val parameterNames = parameterValues.map { it.stringValue?.takeIf(String::isNotEmpty) ?: return null }
            val closureSlots = parameterNames.withIndex().associate { it.value to it.index }
            val body = closureFields["body"]?.let { compileNexaDevExpression(it, closureSlots) } ?: return null
            NexaDevMapExpression(child(fields["collection"]), closureSlots, closureSlots.size, body)
        }
        else -> NexaDevRawExpression(raw)
    }
}

internal fun compileNexaDevExpression(raw: Any?, slots: Map<String, Int> = emptyMap()): NexaDevExpressionProgram? {
    val expression = raw as? JSONObject ?: return null
    val iterator = expression.keys()
    if (!iterator.hasNext()) return null
    val wireKind = iterator.next()
    val kind = NexaDevExprDispatchKind.decode(wireKind) ?: return null
    val payload = expression.opt(wireKind)
    fun child(value: Any?): NexaDevExpressionProgram =
        compileNexaDevExpression(value, slots) ?: NexaDevRawExpression(decodeNexaDevValue(value))
    return when (kind) {
        NexaDevExprDispatchKind.LOCATED -> {
            val fields = payload as? JSONObject ?: return null
            val expression = compileNexaDevExpression(fields.opt("expression"), slots) ?: return null
            NexaDevLocatedExpression(decodeNexaDevValue(fields) as? NexaDevValue.ObjectValue ?: return null, expression)
        }
        NexaDevExprDispatchKind.STRING -> NexaDevConstantExpression(NexaDevValue.StringValue(payload as? String ?: ""))
        NexaDevExprDispatchKind.ADAPTIVE_COLOR -> NexaDevConstantExpression(decodeNexaDevValue(payload as? JSONObject ?: JSONObject()))
        NexaDevExprDispatchKind.ENUM_VALUE, NexaDevExprDispatchKind.PLUGIN_ENUM_VALUE -> {
            val fields = payload as? JSONObject ?: return null
            NexaDevConstantExpression(NexaDevValue.StringValue(fields.optString("case_name")))
        }
        NexaDevExprDispatchKind.BOOL -> NexaDevConstantExpression(NexaDevValue.BooleanValue(payload as? Boolean ?: false))
        NexaDevExprDispatchKind.NULL -> NexaDevConstantExpression(NexaDevValue.Null)
        NexaDevExprDispatchKind.NUMBER -> {
            val fields = payload as? JSONObject ?: return null
            NexaDevConstantExpression(decodeNexaDevValue(parseNexaDevNumber(fields.optString("raw"), fields.optString("ty"))))
        }
        NexaDevExprDispatchKind.STATE, NexaDevExprDispatchKind.ANIMATED_STATE,
        NexaDevExprDispatchKind.LOCAL -> {
            val state = payload as? JSONArray ?: return null
            val name = state.optString(0).takeIf(String::isNotEmpty) ?: return null
            NexaDevStateExpression(name, kind == NexaDevExprDispatchKind.ANIMATED_STATE, slots[name])
        }
        NexaDevExprDispatchKind.MEMBER -> {
            val fields = payload as? JSONObject ?: return null
            val memberKind = fields.optJSONObject("kind") ?: return null
            if (!memberKind.has("StructField") && !memberKind.has("ClassField")) return null
            val name = fields.optString("name").takeIf(String::isNotEmpty) ?: return null
            NexaDevMemberExpression(child(fields.opt("base")), name, fields.optBoolean("optional"))
        }
        NexaDevExprDispatchKind.ARITHMETIC -> {
            val fields = payload as? JSONObject ?: return null
            val operation = fields.optString("op")
            if (operation != NexaDevArithmeticOperationKind.SUBTRACT &&
                operation != NexaDevArithmeticOperationKind.MULTIPLY &&
                operation != NexaDevArithmeticOperationKind.DIVIDE &&
                operation != NexaDevArithmeticOperationKind.REMAINDER
            ) return null
            NexaDevArithmeticExpression(
                operation,
                child(fields.opt("left")),
                child(fields.opt("right")),
                fields.optString("ty", "Int32"),
            )
        }
        NexaDevExprDispatchKind.BINARY -> {
            val fields = payload as? JSONObject ?: return null
            val operation = fields.optString("op")
            if (operation != NexaDevBinaryOperationKind.AND &&
                operation != NexaDevBinaryOperationKind.OR &&
                operation != NexaDevBinaryOperationKind.CONTAINS &&
                operation != NexaDevBinaryOperationKind.EQUAL &&
                operation != NexaDevBinaryOperationKind.NOT_EQUAL &&
                operation != NexaDevBinaryOperationKind.LESS &&
                operation != NexaDevBinaryOperationKind.LESS_EQUAL &&
                operation != NexaDevBinaryOperationKind.GREATER &&
                operation != NexaDevBinaryOperationKind.GREATER_EQUAL
            ) return null
            NexaDevBinaryExpression(
                operation,
                child(fields.opt("left")),
                child(fields.opt("right")),
            )
        }
        NexaDevExprDispatchKind.CONDITIONAL -> {
            val fields = payload as? JSONObject ?: return null
            NexaDevConditionalExpression(
                child(fields.opt("condition")),
                child(fields.opt("then_value")),
                child(fields.opt("else_value")),
            )
        }
        NexaDevExprDispatchKind.ARRAY, NexaDevExprDispatchKind.SET -> {
            val rawValues = payload as? JSONArray ?: JSONArray()
            NexaDevCollectionLiteralExpression(
                (0 until rawValues.length()).map { child(rawValues.opt(it)) },
                kind == NexaDevExprDispatchKind.SET,
            )
        }
        NexaDevExprDispatchKind.MAP -> {
            val rawEntries = payload as? JSONArray ?: JSONArray()
            val entries = ArrayList<Pair<NexaDevExpressionProgram, NexaDevExpressionProgram>>(rawEntries.length())
            for (index in 0 until rawEntries.length()) {
                val pair = rawEntries.optJSONArray(index) ?: return null
                if (pair.length() != 2) return null
                entries += child(pair.opt(0)) to child(pair.opt(1))
            }
            NexaDevMapLiteralExpression(entries)
        }
        NexaDevExprDispatchKind.PAIR, NexaDevExprDispatchKind.TRIPLE -> {
            val rawValues = payload as? JSONArray ?: return null
            val expectedCount = if (kind == NexaDevExprDispatchKind.PAIR) 2 else 3
            if (rawValues.length() != expectedCount) return null
            NexaDevTupleExpression((0 until rawValues.length()).map { child(rawValues.opt(it)) })
        }
        NexaDevExprDispatchKind.SELECTION -> {
            val fields = payload as? JSONObject ?: return null
            val selector = fields.opt("value") ?: return null
            val rawCases = fields.optJSONArray("cases") ?: JSONArray()
            val cases = ArrayList<Pair<NexaDevExpressionProgram, NexaDevExpressionProgram>>(rawCases.length())
            for (index in 0 until rawCases.length()) {
                val selectionCase = rawCases.optJSONObject(index) ?: return null
                val caseValue = selectionCase.opt("value") ?: return null
                val result = selectionCase.opt("result") ?: return null
                cases.add(child(caseValue) to child(result))
            }
            val fallback = if (fields.has("else_value") && !fields.isNull("else_value")) {
                child(fields.opt("else_value"))
            } else {
                null
            }
            NexaDevSelectionExpression(child(selector), cases, fallback)
        }
        NexaDevExprDispatchKind.ADD, NexaDevExprDispatchKind.CONCAT -> {
            val parts = payload as? JSONArray ?: return null
            if (parts.length() < 2) return null
            val left = child(parts.opt(0))
            val right = child(parts.opt(1))
            if (kind == NexaDevExprDispatchKind.CONCAT) {
                NexaDevConcatExpression(left, right)
            } else {
                NexaDevAddExpression(left, right)
            }
        }
        NexaDevExprDispatchKind.NEGATE -> {
            val fields = payload as? JSONObject ?: return null
            NexaDevArithmeticExpression(
                NexaDevArithmeticOperationKind.SUBTRACT,
                NexaDevConstantExpression(decodeNexaDevValue(parseNexaDevNumber("0", fields.optString("ty", "Int32")))),
                child(fields.opt("value")),
                fields.optString("ty", "Int32"),
            )
        }
        NexaDevExprDispatchKind.NOT -> NexaDevNotExpression(child(payload))
        NexaDevExprDispatchKind.INDEX -> {
            val fields = payload as? JSONObject ?: return null
            NexaDevIndexExpression(child(fields.opt("collection")), child(fields.opt("index")))
        }
        NexaDevExprDispatchKind.CALL -> {
            val call = payload as? JSONObject ?: return null
            val name = call.optString("name").takeIf(String::isNotEmpty) ?: return null
            val typedCall = decodeNexaDevValue(call) as? NexaDevValue.ObjectValue ?: return null
            val arguments = call.optJSONArray("arguments") ?: JSONArray()
            val values = ArrayList<NexaDevExpressionProgram>(arguments.length())
            for (index in 0 until arguments.length()) values += child(arguments.opt(index))
            if (call.optBoolean("is_constructor")) {
                val structFields = structConstructorFields(call, name)
                if (structFields != null && structFields.size == values.size) {
                    NexaDevStructExpression(NexaDevStructShape(structFields), values)
                } else {
                    return null
                }
            } else {
                NexaDevCallExpression(name, typedCall, values)
            }
        }
        NexaDevExprDispatchKind.COLLECTION_TRANSFORM -> {
            val transform = payload as? JSONObject ?: return null
            if (transform.optString("operation") != NexaDevCollectionTransformKind.MAP) return null
            val closure = transform.optJSONObject("closure")?.optJSONObject(NexaDevExprKind.CLOSURE) ?: return null
            val parameters = closure.optJSONArray("parameters") ?: JSONArray()
            if (parameters.length() > 1) return null
            val parameterNames = (0 until parameters.length()).map { parameters.optString(it) }
            if (parameterNames.any(String::isEmpty)) return null
            val closureSlots = parameterNames.withIndex().associate { it.value to it.index }
            val body = compileNexaDevExpression(closure.opt("body"), closureSlots) ?: return null
            NexaDevMapExpression(child(transform.opt("collection")), closureSlots, closureSlots.size, body)
        }
        NexaDevExprDispatchKind.THIS, NexaDevExprDispatchKind.LOCALIZED_TEXT,
        NexaDevExprDispatchKind.INTERPOLATION,
        NexaDevExprDispatchKind.PLUGIN_ENUM_CONSTRUCTOR,
        NexaDevExprDispatchKind.PLUGIN_ENUM_OPTIONAL_CONSTRUCTOR,
        NexaDevExprDispatchKind.COMPONENT_REF_CREATE, NexaDevExprDispatchKind.CONTAINS,
        NexaDevExprDispatchKind.COLLECTION_UTILITY, NexaDevExprDispatchKind.NATIVE_CALL,
        NexaDevExprDispatchKind.NETWORK_FETCH, NexaDevExprDispatchKind.NETWORK_DOWNLOAD,
        NexaDevExprDispatchKind.PATH_JOIN, NexaDevExprDispatchKind.FILE_EXISTS,
        NexaDevExprDispatchKind.FILE_READ_TEXT, NexaDevExprDispatchKind.FILE_READ_BYTES,
        NexaDevExprDispatchKind.FILE_WRITE_TEXT, NexaDevExprDispatchKind.FILE_WRITE_BYTES,
        NexaDevExprDispatchKind.FILE_DELETE, NexaDevExprDispatchKind.BYTES_FROM_TEXT,
        NexaDevExprDispatchKind.BYTES_FROM_ARRAY, NexaDevExprDispatchKind.BYTES_COUNT,
        NexaDevExprDispatchKind.TIME_CALL, NexaDevExprDispatchKind.LOG_CALL,
        NexaDevExprDispatchKind.PERMISSION_OP, NexaDevExprDispatchKind.RANGE,
        NexaDevExprDispatchKind.COALESCE, NexaDevExprDispatchKind.AWAIT,
        NexaDevExprDispatchKind.TRY_AWAIT, NexaDevExprDispatchKind.ICON,
        NexaDevExprDispatchKind.ICON_WITH, NexaDevExprDispatchKind.RESULT_OK,
        NexaDevExprDispatchKind.RESULT_ERR, NexaDevExprDispatchKind.TRY,
        NexaDevExprDispatchKind.IS_REGULAR_WIDTH, NexaDevExprDispatchKind.IS_COMPACT_WIDTH,
        NexaDevExprDispatchKind.IS_REGULAR_HEIGHT, NexaDevExprDispatchKind.IS_COMPACT_HEIGHT,
        NexaDevExprDispatchKind.SCREEN_WIDTH, NexaDevExprDispatchKind.SCREEN_HEIGHT,
        NexaDevExprDispatchKind.SYSTEM_INSET, NexaDevExprDispatchKind.NAVIGATION_CAN_GO_BACK,
        NexaDevExprDispatchKind.NAVIGATION_PUSH_FOR_RESULT,
        NexaDevExprDispatchKind.CLOSURE -> null
    }
}

private data class NexaDevConcatExpression(
    val left: NexaDevExpressionProgram,
    val right: NexaDevExpressionProgram,
) : NexaDevExpressionProgram {
    override fun evaluate(store: NexaDevStateStore, locals: Map<String, Any>, scope: String): Any =
        store.stringify(left.evaluate(store, locals, scope)) + store.stringify(right.evaluate(store, locals, scope))
}

private fun structConstructorFields(call: JSONObject, name: String): List<String>? {
    val typedFields = call.optJSONObject("return_type")?.optJSONObject("Struct")?.optJSONArray("fields")
    if (typedFields != null) {
        return (0 until typedFields.length()).mapNotNull { index ->
            when (val field = typedFields.opt(index)) {
                is JSONArray -> field.optString(0).takeIf(String::isNotEmpty)
                is JSONObject -> field.optString("name").takeIf(String::isNotEmpty)
                else -> null
            }
        }.takeIf { it.isNotEmpty() }
    }
    return null
}

private fun parseNexaDevNumber(raw: String, type: String): Any = when (type) {
    "Int8" -> raw.toByteOrNull() ?: 0
    "Int16" -> raw.toShortOrNull() ?: 0
    "Int32" -> raw.toIntOrNull() ?: 0
    "Int64" -> raw.toLongOrNull() ?: 0L
    "UInt8" -> raw.toUByteOrNull() ?: 0u.toUByte()
    "UInt16" -> raw.toUShortOrNull() ?: 0u.toUShort()
    "UInt32" -> raw.toUIntOrNull() ?: 0u
    "UInt64" -> raw.toULongOrNull() ?: 0uL
    "Float32" -> raw.toFloatOrNull() ?: 0f
    "Float64" -> raw.toDoubleOrNull() ?: 0.0
    else -> if (raw.contains('.')) raw.toDoubleOrNull() ?: 0.0 else raw.toLongOrNull() ?: 0L
}
