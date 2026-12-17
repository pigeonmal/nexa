package dev.nexa.runtime.portable

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.yield
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NexaPortableStartupSessionOwnershipTest {
    @Test
    fun cancellationDuringResourcePreparationStillCompletesSuspendingRelease() = runBlocking {
        var releaseCount = 0
        val job = launch(start = CoroutineStart.UNDISPATCHED) {
            transferPortableStartupResource<String>(
                release = {
                    yield()
                    releaseCount++
                },
            ) {
                awaitCancellation()
            }
        }
        job.cancelAndJoin()
        assertEquals(1, releaseCount)
    }

    @Test
    fun aRejectedPreparationReleasesButReadinessTransfersOwnership() = runBlocking {
        var releaseCount = 0
        assertNull(transferPortableStartupResource<String>(release = { releaseCount++ }) { null })
        assertEquals(1, releaseCount)
        assertEquals("mounted", transferPortableStartupResource(release = { releaseCount++ }) { "mounted" })
        assertEquals(1, releaseCount)
    }
}
