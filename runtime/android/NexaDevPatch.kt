package __NEXA_PACKAGE__

import org.json.JSONObject
import org.json.JSONArray
import java.util.Collections
import java.util.IdentityHashMap

/** A validated, side-effect-free candidate for one typed Dev IR delta. */
internal class NexaDevPreparedPatch(
    val baseModule: JSONObject,
    val candidate: JSONObject,
    val typedCandidate: NexaDevValue.ObjectValue,
    val presentationOnly: Boolean,
    val functionNames: Set<String>?,
    val functionBodiesOnly: Boolean,
    val boundFunctions: Map<String, NexaDevFunctionProgram?>,
    val screenNames: Set<String>?,
    val changedScreens: Map<String, JSONObject>,
    val changedFunctions: Map<String, JSONObject>,
    val boundNodeKinds: IdentityHashMap<JSONObject, NexaDevNodeTag>,
    val boundScreenExpressions: IdentityHashMap<JSONObject, NexaDevExpressionProgram>,
    val uncompiledScreenExpressions: Set<JSONObject>,
    val changeCount: Int,
)

/** Applies declaration records to the immutable MessagePack value tree. */
internal object NexaDevProgramPatch {
    /** Returns a prepared delta, or null when the base or any record is invalid. */
    fun prepare(
        base: NexaDevValue.ObjectValue,
        nativeBase: JSONObject,
        replacements: List<NexaDevDeclarationReplacement>,
        removals: List<NexaDevDeclarationId>,
        orderings: List<NexaDevDeclarationOrdering>,
        moduleUpdates: List<NexaDevModuleUpdate>,
        functionBodies: Map<String, NexaDevFunctionBody> = emptyMap(),
        hasResourceChanges: Boolean = false,
    ): NexaDevPreparedPatch? {
        if (!validDeltaRecords(replacements, removals, orderings, moduleUpdates, functionBodies)) {
            return reject("delta contains conflicting or duplicate records")
        }

        val candidateFields = LinkedHashMap(base.values)
        for (id in removals) {
            if (!mutateDeclaration(id, replacement = null, inModule = candidateFields)) {
                return reject("declaration removal does not match the base")
            }
        }
        for (replacement in replacements) {
            if (!mutateDeclaration(
                    replacement.id,
                    replacement.declaration.wireValue,
                    candidateFields,
                )
            ) {
                return reject("declaration replacement does not match its identity")
            }
        }
        for (ordering in orderings) {
            if (!applyOrdering(ordering, candidateFields)) {
                return reject("declaration ordering does not match the candidate")
            }
        }
        for (update in moduleUpdates) candidateFields[update.kind.wireValue] = update.wireValue
        if (!applyFunctionBodies(functionBodies, candidateFields)) {
            return reject("function body update could not be applied")
        }

        val typedCandidate = NexaDevValue.ObjectValue(candidateFields)
        if (!validModuleShape(typedCandidate)) return reject("candidate module shape is invalid")
        val changedScreens = HashMap<String, JSONObject>()
        val changedFunctions = HashMap<String, JSONObject>()
        val nativeCandidate = applyNativeDelta(
            nativeBase,
            replacements,
            removals,
            orderings,
            moduleUpdates,
            functionBodies,
            changedScreens,
            changedFunctions,
        )
            ?: return reject("candidate module could not be materialized for the native renderer")

        val functionBodiesOnly = functionBodies.isNotEmpty() && replacements.isEmpty() && removals.isEmpty() &&
            orderings.isEmpty() && moduleUpdates.isEmpty()
        val functionNames = if (functionBodiesOnly) functionBodies.keys else null
        val boundFunctions = if (functionBodiesOnly) {
            compileChangedFunctions(changedFunctions, functionBodies)
                ?: return reject("function body could not be compiled")
        } else {
            emptyMap()
        }
        val changedKinds = buildSet {
            replacements.forEach { add(it.id.kind) }
            removals.forEach { add(it.kind) }
            orderings.forEach { add(it.kind) }
            if (functionBodies.isNotEmpty()) add(NexaDevDeclarationKind.Function)
        }
        val canInstallScreenScopes = moduleUpdates.isEmpty() &&
            changedKinds == setOf(NexaDevDeclarationKind.Screen) &&
            removals.none { it.kind == NexaDevDeclarationKind.Screen } &&
            orderings.none { it.kind == NexaDevDeclarationKind.Screen }
        val changedScreenNames = if (canInstallScreenScopes) {
            buildSet<String> {
                replacements.filter { it.id.kind == NexaDevDeclarationKind.Screen }
                    .forEach { add(it.id.name) }
            }
        } else {
            null
        }
        val count = replacements.size + removals.size + orderings.size + moduleUpdates.size + functionBodies.size
        if (count == 0 && !hasResourceChanges) return reject("delta has no changes")
        val boundRecords = when {
            changedScreenNames != null -> bindScreenExpressions(changedScreens.values)
            functionBodiesOnly || count == 0 -> BoundScreenExpressions(
                IdentityHashMap<JSONObject, NexaDevNodeTag>(),
                IdentityHashMap<JSONObject, NexaDevExpressionProgram>(),
                Collections.newSetFromMap(IdentityHashMap<JSONObject, Boolean>()),
            )
            else -> bindScreenExpressions(listOf(nativeCandidate))
        }

        return NexaDevPreparedPatch(
            baseModule = nativeBase,
            candidate = nativeCandidate,
            typedCandidate = typedCandidate,
            presentationOnly = false,
            functionNames = functionNames,
            functionBodiesOnly = functionBodiesOnly,
            boundFunctions = boundFunctions,
            screenNames = changedScreenNames,
            changedScreens = changedScreens,
            changedFunctions = changedFunctions,
            boundNodeKinds = boundRecords.nodeKinds,
            boundScreenExpressions = boundRecords.compiled,
            uncompiledScreenExpressions = boundRecords.uncompiled,
            changeCount = count,
        )
    }

    private fun validDeltaRecords(
        replacements: List<NexaDevDeclarationReplacement>,
        removals: List<NexaDevDeclarationId>,
        orderings: List<NexaDevDeclarationOrdering>,
        moduleUpdates: List<NexaDevModuleUpdate>,
        functionBodies: Map<String, NexaDevFunctionBody>,
    ): Boolean {
        val removed = HashSet<NexaDevDeclarationId>(removals.size)
        if (removals.any { it.kind == NexaDevDeclarationKind.AppBody || !removed.add(it) }) return false
        val replaced = HashSet<NexaDevDeclarationId>(replacements.size)
        if (replacements.any { !replaced.add(it.id) || it.declaration.kind != it.id.kind }) return false
        if (removed.any(replaced::contains)) return false
        val changedFunctions = (removed + replaced).any { it.kind == NexaDevDeclarationKind.Function }
        if (changedFunctions && functionBodies.isNotEmpty()) return false

        val orderedKinds = HashSet<NexaDevDeclarationKind>(orderings.size)
        if (orderings.any {
                it.kind == NexaDevDeclarationKind.AppBody || !orderedKinds.add(it.kind) ||
                    it.names.size != it.names.toSet().size
            }
        ) return false
        val updatedKinds = HashSet<NexaDevModuleUpdateKind>(moduleUpdates.size)
        if (moduleUpdates.any { !updatedKinds.add(it.kind) }) return false
        if (functionBodies.keys.any(String::isEmpty)) return false
        return true
    }

    private fun mutateDeclaration(
        id: NexaDevDeclarationId,
        replacement: NexaDevValue?,
        inModule: MutableMap<String, NexaDevValue>,
    ): Boolean {
        if (id.name.isEmpty()) return false
        if (id.kind == NexaDevDeclarationKind.AppBody) {
            if (id.name != "app") return false
            val nodes = replacement as? NexaDevValue.ArrayValue ?: return false
            inModule["body"] = nodes
            return true
        }
        val collection = id.kind.collection ?: return false
        val identityField = id.kind.identityField ?: return false
        val declarations = inModule[collection]?.arrayValue ?: return false
        val matches = declarations.indices.filter { index ->
            declarations[index].objectValue?.get(identityField)?.stringValue == id.name
        }
        if (matches.size > 1) return false
        val next = declarations.toMutableList()
        if (replacement != null) {
            val record = replacement.objectValue ?: return false
            if (record[identityField]?.stringValue != id.name) return false
            val index = matches.firstOrNull()
            if (index == null) next.add(replacement) else next[index] = replacement
        } else {
            val index = matches.singleOrNull() ?: return false
            next.removeAt(index)
        }
        inModule[collection] = NexaDevValue.ArrayValue(next)
        return true
    }

    private fun applyOrdering(
        ordering: NexaDevDeclarationOrdering,
        module: MutableMap<String, NexaDevValue>,
    ): Boolean {
        val collection = ordering.kind.collection ?: return false
        val identityField = ordering.kind.identityField ?: return false
        val declarations = module[collection]?.arrayValue ?: return false
        if (declarations.size != ordering.names.size) return false
        val records = HashMap<String, NexaDevValue>(declarations.size)
        for (declaration in declarations) {
            val record = declaration.objectValue ?: return false
            val name = record[identityField]?.stringValue?.takeIf(String::isNotEmpty) ?: return false
            if (records.put(name, declaration) != null) return false
        }
        val ordered = ArrayList<NexaDevValue>(ordering.names.size)
        for (name in ordering.names) ordered.add(records.remove(name) ?: return false)
        if (records.isNotEmpty()) return false
        module[collection] = NexaDevValue.ArrayValue(ordered)
        return true
    }

    private fun applyFunctionBodies(
        updates: Map<String, NexaDevFunctionBody>,
        module: MutableMap<String, NexaDevValue>,
    ): Boolean {
        if (updates.isEmpty()) return true
        val functions = module["functions"]?.arrayValue ?: return false
        val applied = HashSet<String>(updates.size)
        val nextFunctions = ArrayList<NexaDevValue>(functions.size)
        for (value in functions) {
            val original = value.objectValue ?: return false
            val name = original["name"]?.stringValue ?: return false
            val update = updates[name]
            if (update == null) {
                nextFunctions.add(value)
                continue
            }
            if (!applied.add(name)) return false
            val function = LinkedHashMap(original)
            function["body"] = update.expression.wireValue
            if (update.actions == null) {
                function.remove("body_actions")
            } else {
                function["body_actions"] = NexaDevValue.ArrayValue(update.actions.map { it.wireValue })
            }
            nextFunctions.add(NexaDevValue.ObjectValue(function))
        }
        if (applied.size != updates.size) return false
        module["functions"] = NexaDevValue.ArrayValue(nextFunctions)
        return true
    }

    /** Converts only changed records; untouched native sections remain shared. */
    private fun applyNativeDelta(
        base: JSONObject,
        replacements: List<NexaDevDeclarationReplacement>,
        removals: List<NexaDevDeclarationId>,
        orderings: List<NexaDevDeclarationOrdering>,
        moduleUpdates: List<NexaDevModuleUpdate>,
        functionBodies: Map<String, NexaDevFunctionBody>,
        changedScreens: MutableMap<String, JSONObject>,
        changedFunctions: MutableMap<String, JSONObject>,
    ): JSONObject? {
        val module = shallowCopyObject(base)
        for (id in removals) {
            val collection = id.kind.collection ?: return null
            val identity = id.kind.identityField ?: return null
            val values = module.optJSONArray(collection) ?: return null
            val matches = matchingIndices(values, identity, id.name) ?: return null
            if (matches.size != 1) return null
            module.put(collection, arrayWithout(values, matches.single()))
        }
        for (replacement in replacements) {
            val id = replacement.id
            if (id.kind == NexaDevDeclarationKind.AppBody) {
                if (id.name != "app") return null
                val nodes = (replacement.declaration as? NexaDevDeclaration.AppBody)?.nodes ?: return null
                module.put("body", NexaDevValue.ArrayValue(nodes.map { it.wireValue }).toWireValue())
                continue
            }
            val collection = id.kind.collection ?: return null
            val identity = id.kind.identityField ?: return null
            val declaration = replacement.declaration.wireValue.toWireValue() as? JSONObject ?: return null
            if (declaration.optString(identity) != id.name) return null
            if (id.kind == NexaDevDeclarationKind.Screen) changedScreens[id.name] = declaration
            val values = module.optJSONArray(collection) ?: return null
            val matches = matchingIndices(values, identity, id.name) ?: return null
            if (matches.size > 1) return null
            val copy = shallowCopyArray(values)
            if (matches.isEmpty()) copy.put(declaration) else copy.put(matches.single(), declaration)
            module.put(collection, copy)
        }
        for (ordering in orderings) {
            val collection = ordering.kind.collection ?: return null
            val identity = ordering.kind.identityField ?: return null
            val values = module.optJSONArray(collection) ?: return null
            if (values.length() != ordering.names.size) return null
            val records = HashMap<String, JSONObject>(values.length())
            for (index in 0 until values.length()) {
                val declaration = values.optJSONObject(index) ?: return null
                val name = declaration.optString(identity).takeIf(String::isNotEmpty) ?: return null
                if (records.put(name, declaration) != null) return null
            }
            val reordered = JSONArray()
            for (name in ordering.names) reordered.put(records.remove(name) ?: return null)
            if (records.isNotEmpty()) return null
            module.put(collection, reordered)
        }
        for (update in moduleUpdates) module.put(update.kind.wireValue, update.wireValue.toWireValue())
        if (functionBodies.isNotEmpty()) {
            val functions = module.optJSONArray("functions") ?: return null
            val copied = shallowCopyArray(functions)
            val applied = HashSet<String>(functionBodies.size)
            for (index in 0 until functions.length()) {
                val original = functions.optJSONObject(index) ?: return null
                val name = original.optString("name")
                val update = functionBodies[name] ?: continue
                if (name.isEmpty() || !applied.add(name)) return null
                val function = shallowCopyObject(original)
                function.put("body", update.expression.wireValue.toWireValue())
                if (update.actions == null) {
                    function.remove("body_actions")
                } else {
                    function.put(
                        "body_actions",
                        NexaDevValue.ArrayValue(update.actions.map { it.wireValue }).toWireValue(),
                    )
                }
                changedFunctions[name] = function
                copied.put(index, function)
            }
            if (applied.size != functionBodies.size) return null
            module.put("functions", copied)
        }
        if (module.optString("app_name").isEmpty() || module.optJSONArray("body") == null ||
            module.optJSONArray("screens") == null || module.optJSONArray("states") == null ||
            module.optJSONArray("functions") == null
        ) return null
        return module
    }

    private fun matchingIndices(values: JSONArray, identity: String, name: String): List<Int>? {
        val result = ArrayList<Int>(1)
        for (index in 0 until values.length()) {
            val record = values.optJSONObject(index) ?: return null
            if (record.optString(identity) == name) result += index
        }
        return result
    }

    private fun arrayWithout(values: JSONArray, removed: Int): JSONArray = JSONArray().also { copy ->
        for (index in 0 until values.length()) if (index != removed) copy.put(values.opt(index))
    }

    private fun shallowCopyObject(value: JSONObject): JSONObject = JSONObject().also { copy ->
        val keys = value.keys()
        while (keys.hasNext()) {
            val key = keys.next()
            copy.put(key, value.opt(key))
        }
    }

    private fun shallowCopyArray(value: JSONArray): JSONArray = JSONArray().also { copy ->
        for (index in 0 until value.length()) copy.put(value.opt(index))
    }

    private fun compileChangedFunctions(
        declarations: Map<String, JSONObject>,
        bodies: Map<String, NexaDevFunctionBody>,
    ): Map<String, NexaDevFunctionProgram?>? {
        val names = bodies.keys
        if (declarations.keys != names) return null
        val result = HashMap<String, NexaDevFunctionProgram?>(names.size)
        for ((name, function) in declarations) {
            if (name.isEmpty() || function.optString("name") != name ||
                result.put(name, NexaDevFunctionProgram.compile(function, bodies[name])) != null
            ) {
                return null
            }
        }
        return result.takeIf { it.size == names.size }
    }

    internal data class BoundScreenExpressions(
        val nodeKinds: IdentityHashMap<JSONObject, NexaDevNodeTag>,
        val compiled: IdentityHashMap<JSONObject, NexaDevExpressionProgram>,
        val uncompiled: Set<JSONObject>,
    )

    /** Compile changed screen operands on the socket worker before UI commit. */
    private fun bindScreenExpressions(screens: Collection<JSONObject>): BoundScreenExpressions {
        val nodeKinds = IdentityHashMap<JSONObject, NexaDevNodeTag>()
        val compiled = IdentityHashMap<JSONObject, NexaDevExpressionProgram>()
        val uncompiled = Collections.newSetFromMap(IdentityHashMap<JSONObject, Boolean>())
        val visited = Collections.newSetFromMap(IdentityHashMap<Any, Boolean>())
        val pending = ArrayDeque<Any>()
        pending.addAll(screens)
        while (pending.isNotEmpty()) {
            when (val value = pending.removeLast()) {
                is JSONObject -> {
                    if (!visited.add(value)) continue
                    if (value.length() == 1) {
                        val keys = value.keys()
                        if (keys.hasNext()) {
                            val variant = keys.next()
                            NexaDevNodeTag.decode(variant)?.let { nodeKinds[value] = it }
                            if (NexaDevExprDispatchKind.decode(variant) != null) {
                                val program = compileNexaDevExpression(value)
                                if (program == null) uncompiled.add(value) else compiled[value] = program
                            }
                        }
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
        return BoundScreenExpressions(nodeKinds, compiled, uncompiled)
    }

    /** Prepare typed tags and expression programs off the UI thread. */
    internal fun bindNativeProgramRecords(module: JSONObject): BoundScreenExpressions =
        bindScreenExpressions(listOf(module))

    private fun validModuleShape(module: NexaDevValue.ObjectValue): Boolean =
        module.values["app_name"]?.stringValue?.isNotEmpty() == true &&
            module.values["body"]?.arrayValue != null &&
            module.values["screens"]?.arrayValue != null &&
            module.values["states"]?.arrayValue != null &&
            module.values["functions"]?.arrayValue != null

    private fun reject(reason: String): NexaDevPreparedPatch? {
        android.util.Log.w("NexaDevRuntime", "Rejected Dev IR delta: $reason")
        return null
    }
}
