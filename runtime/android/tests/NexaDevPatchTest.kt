package __NEXA_PACKAGE__

import androidx.compose.runtime.snapshots.Snapshot
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotSame
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Behavioural tests for the DevRuntime patch engine.
 *
 * These run on the JVM with a real `org.json` implementation so path
 * validation, conflict detection, copy-on-write preparation and the classified
 * commit paths are exercised without an emulator.
 */
class NexaDevPatchTest {
    @Test
    fun frameFenceRequiresTheCompositionRequestItArmed() {
        val fence = NexaDevFrameFence()
        val initialRequest = fence.compositionRequest
        var presentedRevision: String? = null
        fence.onPresented = { revision, _ -> presentedRevision = revision }
        assertFalse(fence.needsPresentationCheck(initialRequest))

        fence.arm("dev-android-2", generation = 7)

        val armedRequest = fence.compositionRequest
        assertEquals(initialRequest + 1, armedRequest)
        assertTrue(fence.needsPresentationCheck(armedRequest))
        assertFalse(fence.needsPresentationCheck(initialRequest))
        assertFalse(fence.presented(generation = 7, compositionRequest = initialRequest))
        assertNull(presentedRevision)
        assertTrue(fence.presented(generation = 7, compositionRequest = armedRequest))
        assertFalse(fence.needsPresentationCheck(armedRequest))
        assertEquals("dev-android-2", presentedRevision)
        assertFalse(fence.presented(generation = 7, compositionRequest = armedRequest))
    }

    @Test
    fun compiledDevExpressionsCoverArithmeticClosuresAndFixedFunctionSlots() {
        val arithmetic = JSONObject(
            """{"Arithmetic":{"op":"Subtract","left":{"Number":{"raw":"4","ty":"Int32"}},"right":{"Number":{"raw":"2","ty":"Int32"}},"ty":"Int32"}}""",
        )
        assertNotNull(compileNexaDevExpression(arithmetic))

        val map = JSONObject(
            """{"CollectionTransform":{"operation":"Map","collection":{"State":["balls",{"Array":{"Numeric":"Float64"}}]},"closure":{"Closure":{"parameters":["ball"],"body":{"State":["ball",{"Struct":{"name":"Ball"}}]}}}}}""",
        )
        assertNotNull(compileNexaDevExpression(map))

        val function = JSONObject(
            """{"parameters":[{"name":"ball"},{"name":"width"}],"locals":[{"name":"nextX","initial":{"Member":{"base":{"State":["ball",{"Struct":{"name":"Ball"}}]},"name":"x","kind":{"StructField":null}}}}],"body":{"State":["nextX",{"Numeric":"Float64"}]}}""",
        )
        val program = NexaDevFunctionProgram.compile(function)
        assertNotNull(program)
        assertEquals(3, program?.slotCount)
        assertEquals(0, program?.slots?.get("ball"))
        assertEquals(1, program?.slots?.get("width"))
        assertEquals(2, program?.slots?.get("nextX"))
    }

    @Test
    fun synchronousStatementFunctionsCompileLetAndReturnIntoFixedSlots() {
        val function = JSONObject(
            """{"is_async":false,"parameters":[{"name":"x"}],"locals":[],"body_actions":[{"Let":{"name":"nextX","value":{"Add":[{"State":["x",{"Numeric":"Float64"}]},{"Number":{"raw":"1.0","ty":"Float64"}}]}}},{"Return":{"value":{"State":["nextX",{"Numeric":"Float64"}]}}}]}""",
        )

        val program = NexaDevFunctionProgram.compile(function)

        assertNotNull(program)
        assertEquals(2, program?.slotCount)
        assertEquals(0, program?.slots?.get("x"))
        assertEquals(1, program?.slots?.get("nextX"))
    }

    @Test
    fun optionalStringTreatsJsonNullAsAbsent() {
        val fields = JSONObject()
            .put("focused", JSONObject.NULL)
            .put("font_family", JSONObject.NULL)

        assertNull(fields.nexaDevOptionalString("focused"))
        assertNull(JSONObject().nexaDevOptionalString("focused"))
        assertEquals("emailFocused", JSONObject().put("focused", "emailFocused").nexaDevOptionalString("focused"))
        assertNull(fields.nexaDevOptionalString("font_family"))
        assertEquals("Gilroy", JSONObject().put("font_family", "Gilroy").nexaDevOptionalString("font_family"))
    }

    @Test
    fun nativeIntWritesKeepTheObservedLongStateSlot() {
        val slots = NexaDevStateSlots()
        val key = "app/state/selectedTab"
        slots[key] = 0L

        slots[key] = 1

        assertEquals(1L, slots[key])
    }

    @Test
    fun navigationScreenScopesFallBackToAppStateUnlessTheyOwnTheName() {
        val routeScope = "navigator/root/entry/route-1/screen/LifecycleCases"

        assertEquals("app/state/appActivations", nexaDevStateStorageKey("appActivations", routeScope, false))
        assertEquals("$routeScope/state/appearances", nexaDevStateStorageKey("appearances", routeScope, true))
        assertEquals("app/state/appActivations", nexaDevStateStorageKey("appActivations", "screen/LifecycleCases", false))
        assertEquals("component/LifecycleCases/state/local", nexaDevStateStorageKey("local", "component/LifecycleCases", false))
    }

    @Test
    fun rootNavigationCommandsResolveToTheActiveNativeStack() {
        val locals = mapOf("__nexa_navigation_stack_identity" to "app/root/Catalog")

        assertEquals(
            "app/root/Catalog",
            resolveNavigationCommandNavigatorId("app/root", locals, "screen/Catalog"),
        )
        assertEquals(
            "app/root/Catalog",
            resolveNavigationCommandNavigatorId(null, locals, "screen/Catalog"),
        )
        assertEquals(
            "tab/Orders",
            resolveNavigationCommandNavigatorId("tab/Orders", locals, "screen/Catalog"),
        )
    }

    @Test
    fun navigationRouteObjectsRestoreStructFieldsAndNestedCollections() {
        val encoded = JSONObject().put(
            "payload",
            nexaDevRouteJsonValue(
                mapOf(
                    "id" to 7,
                    "title" to "Route payload",
                    "items" to listOf(mapOf("name" to "Nested")),
                    "optional" to JSONObject.NULL,
                ),
            ),
        ).toString()
        val serializedPayload = JSONObject(encoded).opt("payload")
        assertTrue(serializedPayload is JSONObject)
        val routeValue = nexaDevRouteValue(serializedPayload) as Map<*, *>

        assertEquals(7, routeValue["id"])
        assertEquals("Route payload", routeValue["title"])
        assertEquals("Nested", (routeValue["items"] as List<*>).single().let { it as Map<*, *> }["name"])
        assertSame(JSONObject.NULL, routeValue["optional"])
    }

    private fun module(
        body: String = "[]",
        screens: String = "[]",
        states: String = "[]",
        functions: String = "[]",
        components: String = "[]",
    ): JSONObject = JSONObject()
        .put("app_name", "PatchTest")
        .put("body", JSONArray(body))
        .put("screens", JSONArray(screens))
        .put("states", JSONArray(states))
        .put("functions", JSONArray(functions))
        .put("components", JSONArray(components))

    private fun typed(module: JSONObject) = decodeNexaDevValue(module) as NexaDevValue.ObjectValue

    private fun kind(value: String): NexaDevDeclarationKind =
        NexaDevDeclarationKind.values().single { it.wireValue == value }

    private fun id(kind: String, name: String) = NexaDevDeclarationId(kind(kind), name)

    private fun bodyReplacement(nodes: JSONArray): List<NexaDevDeclarationReplacement> {
        val typedNodes = decodeNexaDevValue(nodes) as NexaDevValue.ArrayValue
        return listOf(NexaDevDeclarationReplacement(
            id("app_body", "app"),
            NexaDevDeclaration.AppBody(typedNodes.values.map { NexaDevTaggedRecord.node(it) }),
        ))
    }

    private fun declarationReplacement(wireKind: String, name: String, value: JSONObject) =
        NexaDevDeclarationReplacement(
            id(wireKind, name),
            NexaDevDeclaration.decode(kind(wireKind), decodeNexaDevValue(value)),
        )

    @Test
    fun typedBodyReplacementBuildsCandidateWithoutMutatingBase() {
        val base = module(body = """[{"Text":{"text":"before"}}]""")
        val original = base.toString()
        val prepared = NexaDevProgramPatch.prepare(
            typed(base),
            base,
            bodyReplacement(JSONArray("""[{"Text":{"text":"after"}}]""")),
            emptyList(),
            emptyList(),
            emptyList(),
        )

        assertNotNull(prepared)
        assertNotSame(base, prepared?.candidate)
        assertEquals("after", prepared?.candidate?.optJSONArray("body")
            ?.optJSONObject(0)?.optJSONObject("Text")?.optString("text"))
        assertEquals(original, base.toString())
    }

    @Test
    fun typedScreenReplacementInvalidatesOnlyItsNamedScreenScope() {
        val base = module(screens = """[{"name":"Home","states":[]},{"name":"Settings","states":[]}]""")
        val next = JSONObject().put("name", "Settings").put("states", JSONArray())
            .put("body", JSONArray("""[{"Text":{"text":"next"}}]"""))
        val prepared = NexaDevProgramPatch.prepare(
            typed(base),
            base,
            listOf(declarationReplacement("screen", "Settings", next)),
            emptyList(),
            emptyList(),
            emptyList(),
        )

        assertNotNull(prepared)
        assertEquals(setOf("Settings"), prepared?.screenNames)
        assertEquals("Home", prepared?.candidate?.optJSONArray("screens")?.optJSONObject(0)?.optString("name"))
        val textNode = prepared?.changedScreens?.get("Settings")
            ?.optJSONArray("body")?.optJSONObject(0)
        assertEquals(NexaDevNodeTag.TEXT, textNode?.let { prepared?.boundNodeKinds?.get(it) })
    }

    @Test
    fun explicitOrderingReordersDeclarationsAfterReplacement() {
        val base = module(screens = """[{"name":"A"},{"name":"B"}]""")
        val ordering = listOf(NexaDevDeclarationOrdering(kind("screen"), listOf("B", "A")))
        val prepared = NexaDevProgramPatch.prepare(typed(base), base, emptyList(), emptyList(), ordering, emptyList())

        assertNotNull(prepared)
        val screens = prepared?.candidate?.optJSONArray("screens")
        assertEquals("B", screens?.optJSONObject(0)?.optString("name"))
        assertEquals("A", screens?.optJSONObject(1)?.optString("name"))
        assertNull(prepared?.screenNames)
    }

    @Test
    fun typedRemovalRemovesTheNamedDeclarationAndRetainsOtherRecords() {
        val base = module(screens = """[{"name":"A"},{"name":"B"}]""")
        val removals = listOf(id("screen", "A"))
        val prepared = NexaDevProgramPatch.prepare(typed(base), base, emptyList(), removals, emptyList(), emptyList())

        assertNotNull(prepared)
        assertEquals(1, prepared?.candidate?.optJSONArray("screens")?.length())
        assertEquals("B", prepared?.candidate?.optJSONArray("screens")?.optJSONObject(0)?.optString("name"))
        assertNull(prepared?.screenNames)
    }

    @Test
    fun mismatchedStableIdentityAndOrderingAreRejected() {
        val base = module(screens = """[{"name":"A"}]""")
        val wrongReplacement = listOf(declarationReplacement("screen", "A", JSONObject().put("name", "B")))
        assertNull(NexaDevProgramPatch.prepare(typed(base), base, wrongReplacement, emptyList(), emptyList(), emptyList()))

        val wrongOrdering = listOf(NexaDevDeclarationOrdering(kind("screen"), listOf("missing")))
        assertNull(NexaDevProgramPatch.prepare(typed(base), base, emptyList(), emptyList(), wrongOrdering, emptyList()))
        assertNull(NexaDevProgramPatch.prepare(typed(base), base, emptyList(), emptyList(), emptyList(), emptyList()))
    }

    @Test
    fun functionBodyDeltaUsesTheCompiledFunctionPath() {
        val function = JSONObject()
            .put("name", "heading")
            .put("parameters", JSONArray())
            .put("locals", JSONArray())
            .put("body", JSONObject().put("String", "after"))
        val base = module(functions = """[{"name":"heading","parameters":[],"locals":[],"body":{"String":"before"}}]""")
        val bodies = mapOf(
            "heading" to NexaDevFunctionBody(
                NexaDevTaggedRecord.expression(
                    NexaDevValue.ObjectValue(mapOf("String" to NexaDevValue.StringValue("after"))),
                ),
                null,
            ),
        )
        val prepared = NexaDevProgramPatch.prepare(
            typed(base),
            base,
            emptyList(),
            emptyList(),
            emptyList(),
            emptyList(),
            functionBodies = bodies,
        )

        assertNotNull(prepared)
        assertTrue(prepared?.functionBodiesOnly == true)
        assertEquals("after", prepared?.candidate?.optJSONArray("functions")
            ?.optJSONObject(0)?.optJSONObject("body")?.optString("String"))
        assertNotNull(NexaDevFunctionProgram.compile(function))
    }

    @Test
    fun typedOptionalModuleValueCanExplicitlyBecomeNull() {
        val base = module().put("status_bar", JSONObject().put("hidden", false))
        val updates = listOf(NexaDevModuleUpdate.StatusBar(NexaDevValue.Null))
        val prepared = NexaDevProgramPatch.prepare(typed(base), base, emptyList(), emptyList(), emptyList(), updates)

        assertNotNull(prepared)
        assertTrue(prepared?.candidate?.isNull("status_bar") == true)
    }

    @Test
    fun resourceOnlyDeltaMayCarryNoProgramDeclarations() {
        val base = module()
        val prepared = NexaDevProgramPatch.prepare(
            typed(base), base, emptyList(), emptyList(), emptyList(), emptyList(), hasResourceChanges = true,
        )
        assertNotNull(prepared)
        assertEquals(0, prepared?.changeCount)
    }
}
