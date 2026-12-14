package dev.nexa.runtime.portable

import org.junit.Assert.assertThrows
import org.junit.Test

class NexaAotStateHandoffTest {
    @Test
    fun acceptsFullTypedIdentityAndRejectsDuplicateOrForeignIdentity() {
        val identity = NexaAotStateIdentity(
            appIdentity = "dev.nexa.handoff",
            declarationOwner = 7u,
            mountedInstance = 11uL,
            collectionItemKey = NexaCollectionItemKey.StringKey("row-1"),
            stateDeclaration = 13u,
        )
        val context = context(identity.appIdentity)
        val entry = NexaAotStateEntry(identity, ByteArray(32) { 3 }, NexaAotStateValue.I32(42))
        NexaAotStateHandoffPreflight.validate(
            NexaAotStateHandoffInput(context, listOf(1u, 2u), listOf(entry)),
        )

        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoffPreflight.validate(
                NexaAotStateHandoffInput(context, emptyList(), listOf(entry, entry)),
            )
        }
        val foreign = entry.copy(identity = identity.copy(appIdentity = "dev.attacker"))
        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoffPreflight.validate(
                NexaAotStateHandoffInput(context, emptyList(), listOf(foreign)),
            )
        }
    }

    @Test
    fun rejectsBadDigestsAndOversizedNestedPayloadBeforeEncoding() {
        val context = context("dev.nexa.handoff").copy(sourceSchemaDigest = ByteArray(31))
        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoffPreflight.validate(NexaAotStateHandoffInput(context, emptyList(), emptyList()))
        }

        val identity = NexaAotStateIdentity("dev.nexa.handoff", 1u, 1uL, null, 2u)
        val huge = NexaAotStateValue.Bytes(ByteArray(NexaAotStateHandoffPreflight.MAX_AGGREGATE_VALUE_BYTES + 1))
        val entry = NexaAotStateEntry(identity, ByteArray(32), huge)
        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoffPreflight.validate(
                NexaAotStateHandoffInput(context("dev.nexa.handoff"), emptyList(), listOf(entry)),
            )
        }
    }

    private fun context(appIdentity: String) = NexaAotStateHandoffContext(
        appIdentity = appIdentity,
        hostId = "android.host",
        sourceReleaseSequence = 4uL,
        sourceGeneration = 8uL,
        snapshotRevision = 15uL,
        sourceSchemaDigest = ByteArray(32) { 1 },
        candidateArtifactDigest = ByteArray(32) { 2 },
    )
}
