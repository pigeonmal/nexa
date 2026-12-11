package __NEXA_PACKAGE__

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

    private fun operations(vararg values: String): JSONArray = JSONArray().apply {
        values.forEach { put(JSONObject(it)) }
    }

    @Test
    fun nestedSetBuildsCandidateWithoutMutatingBase() {
        val base = module(body = """[{"Text":{"text":"before"}}]""")
        val before = base.toString()
        val prepared = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":["body", "0", "Text", "text"],"value":"after"}"""),
        )
        assertTrue(prepared != null)
        prepared!!
        assertEquals("before", base.getJSONArray("body").getJSONObject(0).getJSONObject("Text").getString("text"))
        assertEquals("after", prepared.candidate.getJSONArray("body").getJSONObject(0).getJSONObject("Text").getString("text"))
        assertEquals(before, base.toString())
        assertNotSame(base, prepared.candidate)
        assertSame(base, prepared.baseModule)
    }

    @Test
    fun unchangedSiblingsShareTheOriginalBranch() {
        val base = module(
            body = """[{"Text":{"text":"a"}},{"Text":{"text":"b"}}]""",
        )
        val prepared = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":["body", "1", "Text", "text"],"value":"c"}"""),
        )!!
        val originalRows = base.getJSONArray("body")
        val candidateRows = prepared.candidate.getJSONArray("body")
        // The patched row is copied; the untouched row keeps structural sharing.
        assertSame(originalRows.get(0), candidateRows.get(0))
        assertNotSame(originalRows.get(1), candidateRows.get(1))
    }

    @Test
    fun invalidPointerIsRejected() {
        val base = module()
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"set","path":"body/0","value":1}""")))
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"set","path":["body",2],"value":1}""")))
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"set","path":["body",null],"value":1}""")))
    }

    @Test
    fun rootReplacementWithNonObjectIsRejected() {
        val base = module()
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"set","path":[],"value":1}""")))
    }

    @Test
    fun rootRemovalIsRejected() {
        val base = module()
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"remove","path":[]}""")))
    }

    @Test
    fun batchedRootReplacementIsRejected() {
        val base = module()
        val replacement = module(body = """[{"Text":{"text":"replaced"}}]""")
        assertNull(
            NexaDevProgramPatch.prepare(
                base,
                operations(
                    """{"op":"set","path":[],"value":$replacement}""",
                    """{"op":"set","path":["version"],"value":2}"""
                )
            )
        )
    }

    @Test
    fun escapedPathSegmentsAreDecoded() {
        val base = module(body = """[{"Text":{"~key":"x"}}]""")
        val prepared = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":["body", "0", "Text", "~key"],"value":"y"}"""),
        )!!
        assertEquals(
            "y",
            prepared.candidate.getJSONArray("body").getJSONObject(0).getJSONObject("Text").getString("~key"),
        )
    }

    @Test
    fun duplicateAndAncestorPathsAreRejected() {
        val base = module(body = """[{"Text":{"text":"x"}}]""")
        assertNull(
            NexaDevProgramPatch.prepare(
                base,
                operations(
                    """{"op":"set","path":["body", "0", "Text", "text"],"value":"a"}""",
                    """{"op":"set","path":["body", "0", "Text", "text"],"value":"b"}""",
                ),
            ),
        )
        assertNull(
            NexaDevProgramPatch.prepare(
                base,
                operations(
                    """{"op":"remove","path":["body", "0"]}""",
                    """{"op":"set","path":["body", "0", "Text"],"value":{}}""",
                ),
            ),
        )
    }

    @Test
    fun missingAndOutOfRangeTargetsAreRejected() {
        val base = module(body = """[{"Text":{"text":"x"}}]""")
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"remove","path":["missing"]}""")))
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"set","path":["body", "4", "Text", "text"],"value":"a"}""")))
    }

    @Test
    fun validArrayRemovalProducesAnEmptyBody() {
        val base = module(body = """[{"Text":{"text":"x"}}]""")
        val prepared = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"remove","path":["body", "0"]}"""),
        )

        assertEquals(0, prepared?.candidate?.getJSONArray("body")?.length())
    }

    @Test
    fun candidateRootMustKeepTheModuleShape() {
        val base = module()
        // Setting a whole required section to a non-array breaks the shape.
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"set","path":["body"],"value":"nope"}""")))
    }

    @Test
    fun presentationOnlyClassificationRecognizesNestedPresentationValues() {
        val base = module(body = """[{"Text":{"text":"x","font_size":12}}]""")
        val presentation = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":["body", "0", "Text", "font_size"],"value":18}"""),
        )!!
        assertTrue(presentation.presentationOnly)
        assertFalse(presentation.functionBodiesOnly)
        assertNull(presentation.screenIndices)

        val staticColor = NexaDevProgramPatch.prepare(
            module(body = """[{"Column":{"style":{"background":{"Static":{"red":10,"green":20,"blue":30,"alpha":255}}}}}]"""),
            operations("""{"op":"set","path":["body", "0", "Column", "style", "background", "Static", "red"],"value":240}"""),
        )!!
        assertTrue(staticColor.presentationOnly)

        val textValue = NexaDevProgramPatch.prepare(
            module(body = """[{"Text":{"value":{"String":"Before"}}}]"""),
            operations("""{"op":"set","path":["body", "0", "Text", "value", "String"],"value":"After"}"""),
        )!!
        assertTrue(textValue.presentationOnly)

        val structural = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":["body", "0", "Text"],"value":{}}"""),
        )!!
        assertFalse(structural.presentationOnly)
    }

    @Test
    fun functionBodyOnlyClassificationIsDetected() {
        val base = module(
            functions = """[{"name":"increment","body":[],"body_actions":[]}]""",
        )
        val prepared = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":["functions", "0", "body"],"value":[]}"""),
        )!!
        assertTrue(prepared.functionBodiesOnly)
        assertFalse(prepared.presentationOnly)

        val actions = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":["functions", "0", "body_actions"],"value":[]}"""),
        )!!
        assertTrue(actions.functionBodiesOnly)
    }

    @Test
    fun screenScopedClassificationCollectsIndices() {
        val base = module(
            screens = """[{"name":"Home","body":[]},{"name":"Settings","body":[]}]""",
        )
        val prepared = NexaDevProgramPatch.prepare(
            base,
            operations(
                """{"op":"set","path":["screens", "0", "body"],"value":[]}""",
                """{"op":"set","path":["screens", "1", "name"],"value":"Preferences"}""",
            ),
        )!!
        assertEquals(setOf(0, 1), prepared.screenIndices)
        assertFalse(prepared.presentationOnly)
        assertFalse(prepared.functionBodiesOnly)
    }

    @Test
    fun mixedScopeFallsBackToFullInstall() {
        val base = module(screens = """[{"name":"Home","body":[]}]""")
        val prepared = NexaDevProgramPatch.prepare(
            base,
            operations(
                """{"op":"set","path":["screens", "0", "body"],"value":[]}""",
                """{"op":"set","path":["app_name"],"value":"Renamed"}""",
            ),
        )!!
        assertNull(prepared.screenIndices)
        assertFalse(prepared.presentationOnly)
        assertFalse(prepared.functionBodiesOnly)
    }

    @Test
    fun nestedSetOnNewPropertyBuildsCandidateWithoutMutatingBase() {
        val base = module(body = """[{"Text":{"text":"before"}}]""")
        val before = base.toString()
        val prepared = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":["body", "0", "Text", "font_size"],"value":18}"""),
        )
        assertTrue(prepared != null)
        prepared!!
        assertFalse(base.getJSONArray("body").getJSONObject(0).getJSONObject("Text").has("font_size"))
        assertEquals(18, prepared.candidate.getJSONArray("body").getJSONObject(0).getJSONObject("Text").getInt("font_size"))
        assertEquals("before", prepared.candidate.getJSONArray("body").getJSONObject(0).getJSONObject("Text").getString("text"))
        assertEquals(before, base.toString())
        assertTrue(prepared.presentationOnly)
    }

    @Test
    fun arrayAppendAndRemoveOperations() {
        val base = module(body = """[{"Text":{"text":"row0"}}]""")
        val appended = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":["body", "-"],"value":{"Text":{"text":"row1"}}}"""),
        )!!
        assertEquals(2, appended.candidate.getJSONArray("body").length())
        assertEquals("row1", appended.candidate.getJSONArray("body").getJSONObject(1).getJSONObject("Text").getString("text"))

        val removed = NexaDevProgramPatch.prepare(
            appended.candidate,
            operations("""{"op":"remove","path":["body", "0"]}"""),
        )!!
        assertEquals(1, removed.candidate.getJSONArray("body").length())
        assertEquals("row1", removed.candidate.getJSONArray("body").getJSONObject(0).getJSONObject("Text").getString("text"))
    }

    @Test
    fun rootReplacementWithValidModule() {
        val base = module(body = """[{"Text":{"text":"initial"}}]""")
        val replacement = module(body = """[{"Text":{"text":"replaced"}}]""")
        val prepared = NexaDevProgramPatch.prepare(
            base,
            operations("""{"op":"set","path":[],"value":$replacement}"""),
        )!!
        assertEquals("replaced", prepared.candidate.getJSONArray("body").getJSONObject(0).getJSONObject("Text").getString("text"))
    }

    @Test
    fun removeNonexistentPropertyIsRejected() {
        val base = module(body = """[{"Text":{"text":"x"}}]""")
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"remove","path":["body", "0", "Text", "nonexistent"]}""")))
    }

    @Test
    fun unsupportedOperationKindsAreRejected() {
        val base = module()
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"move","path":["body", "0"],"value":1}""")))
        assertNull(NexaDevProgramPatch.prepare(base, operations("""{"op":"add","path":["body", "0"],"value":1}""")))
    }

    @Test
    fun emptyOperationListIsRejected() {
        assertNull(NexaDevProgramPatch.prepare(module(), JSONArray()))
    }
}
