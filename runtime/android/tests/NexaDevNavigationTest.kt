package __NEXA_PACKAGE__

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** Regression tests for route selection and back-stack mutations in DevRuntime. */
class NexaDevNavigationTest {
    private data class Entry(
        val id: String,
        val routeData: Boolean,
        val screen: String? = null,
        val entryId: String? = null,
        val destinationRoute: String? = null,
    )

    @Test
    fun popToRouteMatchesScreenPayloadOnSharedNativeDestinationAndKeepsLatestMatch() {
        val stack = listOf(
            Entry("graph", routeData = false, destinationRoute = "root"),
            Entry("root", routeData = true, screen = "Home", entryId = "home", destinationRoute = "nexa/{routeData}"),
            Entry("catalog-1", routeData = true, screen = "Catalog", entryId = "catalog-1", destinationRoute = "nexa/{routeData}"),
            Entry("details", routeData = true, screen = "Details", entryId = "details", destinationRoute = "nexa/{routeData}"),
            Entry("catalog-2", routeData = true, screen = "Catalog", entryId = "catalog-2", destinationRoute = "nexa/{routeData}"),
        )

        val target = nexaFindLastNavigationEntryForRoute(
            entries = stack,
            targetRoute = "Catalog",
            destinationRoute = { it.destinationRoute },
            screenName = { it.screen },
        )

        assertEquals("catalog-2", target?.id)
        assertNull(
            nexaFindLastNavigationEntryForRoute(
                entries = stack,
                targetRoute = "Settings",
                destinationRoute = { it.destinationRoute },
                screenName = { it.screen },
            ),
        )
    }

    @Test
    fun popToEntryMatchesEntryIdentityAndSupportsNativeRouteFallback() {
        val stack = listOf(
            Entry("graph", routeData = false, destinationRoute = "root"),
            Entry("root", routeData = true, screen = "Home", entryId = "home", destinationRoute = "nexa/{routeData}"),
            Entry("details-1", routeData = true, screen = "Details", entryId = "entry-1", destinationRoute = "nexa/{routeData}"),
            Entry("details-2", routeData = true, screen = "Details", entryId = "entry-2", destinationRoute = "nexa/{routeData}"),
            Entry("legacy", routeData = true, screen = "Legacy", entryId = "legacy", destinationRoute = "legacy-route"),
        )

        val byEntryIdentity = nexaFindFirstNavigationEntry(
            entries = stack,
            targetEntry = "entry-2",
            entryId = { it.entryId },
            destinationRoute = { it.destinationRoute },
        )
        val byNativeRoute = nexaFindFirstNavigationEntry(
            entries = stack,
            targetEntry = "legacy-route",
            entryId = { it.entryId },
            destinationRoute = { it.destinationRoute },
        )

        assertEquals("details-2", byEntryIdentity?.id)
        assertEquals("legacy", byNativeRoute?.id)
        assertNull(
            nexaFindFirstNavigationEntry(
                entries = stack,
                targetEntry = "entry-2-suffix",
                entryId = { it.entryId },
                destinationRoute = { it.destinationRoute },
            ),
        )
    }

    @Test
    fun popToEntryPreservesRootAndTargetWhenNotInclusive() {
        val stack = mutableListOf(
            Entry("graph", routeData = false),
            Entry("root", routeData = true),
            Entry("catalog", routeData = true),
            Entry("details", routeData = true),
            Entry("review", routeData = true),
        )

        val result = popTo(stack, target = "catalog", inclusive = false)

        assertTrue(result)
        assertEquals(listOf("graph", "root", "catalog"), stack.map(Entry::id))
    }

    @Test
    fun popToEntryRemovesTargetOnlyWhenInclusive() {
        val stack = mutableListOf(
            Entry("graph", routeData = false),
            Entry("root", routeData = true),
            Entry("catalog", routeData = true),
            Entry("details", routeData = true),
        )

        val result = popTo(stack, target = "catalog", inclusive = true)

        assertTrue(result)
        assertEquals(listOf("graph", "root"), stack.map(Entry::id))
    }

    @Test
    fun popToRootIsANoOpWhenRootIsAlreadyActive() {
        val stack = mutableListOf(
            Entry("graph", routeData = false),
            Entry("root", routeData = true),
        )

        val result = popTo(stack, target = "root", inclusive = false)

        assertTrue(result)
        assertEquals(listOf("graph", "root"), stack.map(Entry::id))
    }

    @Test
    fun missingPopTargetDoesNotMutateTheStack() {
        val stack = mutableListOf(
            Entry("graph", routeData = false),
            Entry("root", routeData = true),
            Entry("details", routeData = true),
        )
        val before = stack.toList()

        val result = popTo(stack, target = "missing", inclusive = false)

        assertFalse(result)
        assertEquals(before, stack)
    }

    private fun popTo(stack: MutableList<Entry>, target: String, inclusive: Boolean): Boolean =
        nexaPopBackStackToEntry(
            currentEntries = { stack },
            targetEntryId = target,
            inclusive = inclusive,
            entryId = Entry::id,
            isScreenEntry = Entry::routeData,
            popBackStack = {
                if (stack.lastOrNull()?.id == "root") {
                    false
                } else if (stack.size > 1) {
                    stack.removeAt(stack.lastIndex)
                    true
                } else {
                    false
                }
            },
        )
}
