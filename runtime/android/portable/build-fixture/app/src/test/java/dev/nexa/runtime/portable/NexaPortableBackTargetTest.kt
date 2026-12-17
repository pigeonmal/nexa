package dev.nexa.runtime.portable

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class NexaPortableBackTargetTest {
    @Test
    fun rootAndUnselectedNavigationDoNotExposeBack() {
        assertFalse(portableRouteCanGoBack("root", "root", hasPreviousEntry = false))
        assertFalse(portableRouteCanGoBack("details", null, hasPreviousEntry = true))
    }

    @Test
    fun onlyCurrentInstanceOfARepeatedDestinationCanPop() {
        assertFalse(portableRouteCanGoBack("details-first", "details-second", hasPreviousEntry = true))
        assertTrue(portableRouteCanGoBack("details-second", "details-second", hasPreviousEntry = true))
    }
}
