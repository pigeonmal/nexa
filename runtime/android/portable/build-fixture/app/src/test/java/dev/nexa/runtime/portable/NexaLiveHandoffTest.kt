package dev.nexa.runtime.portable

import java.nio.ByteBuffer
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Phase 7 Track 1: native NXAH v1 encoder golden vector (bytes generated
 * by the Rust `AotStateHandoff` encoder; the Rust FFI tests decode the
 * same vector and assert identical entries) plus the deterministic
 * Live-deferral arbitration table. JVM-only; no device or native library.
 */
class NexaLiveHandoffTest {
    @Test
    fun encoderMatchesRustGoldenVector() {
        val encoded = NexaAotStateHandoff.encode(goldenInput())
        assertEquals(316, encoded.size)
        assertArrayEquals(HEX.decodeHex(), encoded)
        assertTrue(encoded.copyOfRange(0, 4).contentEquals(byteArrayOf(0x4E, 0x58, 0x41, 0x48)))
    }

    @Test
    fun encoderSortsEntriesByFullIdentity() {
        val input = goldenInput()
        val canonical = NexaAotStateEntry(
            identity = NexaAotStateIdentity(
                appIdentity = "com.example.todo",
                declarationOwner = 7u,
                mountedInstance = 0uL,
                collectionItemKey = null,
                stateDeclaration = 9u,
            ),
            typeFingerprint = ByteArray(32) { 0xA5.toByte() },
            value = NexaAotStateValue.I64(-1),
        )
        val reversed = input.copy(entries = listOf(input.entries[0], canonical))
        val forward = input.copy(entries = listOf(canonical, input.entries[0]))
        assertArrayEquals(
            NexaAotStateHandoff.encode(forward),
            NexaAotStateHandoff.encode(reversed),
        )
    }

    @Test
    fun encoderFailsClosedOnDuplicatesAndControlCharacters() {
        val input = goldenInput()
        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoff.encode(input.copy(entries = listOf(input.entries[0], input.entries[0])))
        }
        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoff.encode(
                input.copy(context = input.context.copy(hostId = "ios.\u0001todo.4")),
            )
        }
    }

    @Test
    fun deferralArbitrationIsDeterministicWithDocumentedPrecedence() {
        fun reason(signals: NexaLiveDeferralSignals) =
            NexaLiveDeferralArbitration.reasonFor(signals)

        assertEquals(NexaPortableLiveDeferReason.SAFE, reason(NexaLiveDeferralSignals()))
        assertEquals(
            NexaPortableLiveDeferReason.UNSAFE_TRANSACTION_BOUNDARY,
            reason(NexaLiveDeferralSignals(textInputFocused = true)),
        )
        assertEquals(
            NexaPortableLiveDeferReason.NONINTERRUPTIBLE_OPERATION,
            reason(NexaLiveDeferralSignals(criticalFlowDepth = 1)),
        )
        assertEquals(
            NexaPortableLiveDeferReason.NONINTERRUPTIBLE_OPERATION,
            reason(NexaLiveDeferralSignals(asyncWorkInFlight = true)),
        )
        assertEquals(
            NexaPortableLiveDeferReason.INCOMPATIBLE_CONTINUATION,
            reason(NexaLiveDeferralSignals(navigationIncompatible = true)),
        )
        assertEquals(
            NexaPortableLiveDeferReason.INCOMPATIBLE_STATE,
            reason(NexaLiveDeferralSignals(stateSchemaIncompatible = true)),
        )
        assertEquals(
            NexaPortableLiveDeferReason.PERSISTENT_MIGRATION_NOT_ROLLBACK_SAFE,
            reason(NexaLiveDeferralSignals(persistentMigrationNotRollbackSafe = true)),
        )

        var all = NexaLiveDeferralSignals(
            nativeTransitionInProgress = true,
            criticalFlowDepth = 2,
            textInputFocused = true,
            asyncWorkInFlight = true,
            navigationIncompatible = true,
            stateSchemaIncompatible = true,
            persistentMigrationNotRollbackSafe = true,
        )
        assertEquals(
            NexaPortableLiveDeferReason.NATIVE_TRANSITION_IN_PROGRESS,
            reason(all),
        )
        all = all.copy(nativeTransitionInProgress = false)
        assertEquals(
            NexaPortableLiveDeferReason.NONINTERRUPTIBLE_OPERATION,
            reason(all),
        )
        all = all.copy(criticalFlowDepth = 0, asyncWorkInFlight = false)
        assertEquals(
            NexaPortableLiveDeferReason.UNSAFE_TRANSACTION_BOUNDARY,
            reason(all),
        )
        all = all.copy(textInputFocused = false)
        assertEquals(
            NexaPortableLiveDeferReason.INCOMPATIBLE_CONTINUATION,
            reason(all),
        )
        all = all.copy(navigationIncompatible = false)
        assertEquals(NexaPortableLiveDeferReason.INCOMPATIBLE_STATE, reason(all))
        all = all.copy(stateSchemaIncompatible = false)
        assertEquals(
            NexaPortableLiveDeferReason.PERSISTENT_MIGRATION_NOT_ROLLBACK_SAFE,
            reason(all),
        )
    }

    @Test
    fun navigationMappingAppliesValidatedStackAboveRoot() {
        // Home (root, template 10) links to Details (20); Other (30) has
        // no parent edge to it.
        val registry = mapOf(7u to 10u, 8u to 20u, 9u to 30u)
        val screens = mapOf(10L to listOf(20L), 20L to emptyList(), 30L to emptyList())
        fun map(path: List<UInt>) = NexaLiveNavigationMapping.map(path, registry, 10L, screens)

        assertEquals(
            NexaLiveNavigationMappingResult.Applied(emptyList()),
            map(emptyList()),
        )
        assertEquals(
            NexaLiveNavigationMappingResult.Applied(emptyList()),
            map(listOf(7u)),
        )
        assertEquals(
            NexaLiveNavigationMappingResult.Applied(listOf(20L)),
            map(listOf(7u, 8u)),
        )
        assertEquals(
            NexaLiveNavigationMappingResult.Incompatible(
                NexaLiveNavigationIncompatibility.MissingDeclaration(99u),
            ),
            map(listOf(7u, 8u, 99u)),
        )
        assertEquals(
            NexaLiveNavigationMappingResult.Incompatible(
                NexaLiveNavigationIncompatibility.MissingScreen(99L),
            ),
            NexaLiveNavigationMapping.map(
                listOf(7u, 8u), registry + (8u to 99u), 10L, screens,
            ),
        )
        assertEquals(
            NexaLiveNavigationMappingResult.Incompatible(
                NexaLiveNavigationIncompatibility.RootMismatch(10L, 20L),
            ),
            map(listOf(8u)),
        )
        assertEquals(
            NexaLiveNavigationMappingResult.Incompatible(
                NexaLiveNavigationIncompatibility.BrokenParentChain(10L, 30L),
            ),
            map(listOf(7u, 9u)),
        )
    }

    @Test
    fun navigationMappingExtractsEdgesFromCandidateAppProgram() {
        val app = NexaPortableAppProgram(
            initialScreen = 10L,
            screens = listOf(
                NexaPortableScreen(
                    id = 10L,
                    title = "Home",
                    content = NexaPortableNode.ColumnNode(
                        id = 1L,
                        spacing = 0f,
                        children = listOf(
                            NexaPortableNode.NavigateNode(
                                id = 2L,
                                title = NexaPortableText.Constant("Details"),
                                destination = 20L,
                            ),
                        ),
                    ),
                ),
                NexaPortableScreen(
                    id = 20L,
                    title = "Details",
                    content = NexaPortableNode.TextNode(3L, NexaPortableText.Constant("hi")),
                ),
            ),
        )
        val registry = mapOf(7u to 10u, 8u to 20u)
        assertEquals(
            NexaLiveNavigationMappingResult.Applied(listOf(20L)),
            NexaLiveNavigationMapping.map(listOf(7u, 8u), registry, app),
        )
        // A deferral signal derived from an incompatible mapping is the
        // documented incompatible-continuation reason.
        val incompatible = NexaLiveNavigationMapping.map(listOf(7u, 42u), registry, app)
        assertTrue(incompatible is NexaLiveNavigationMappingResult.Incompatible)
        assertEquals(
            NexaPortableLiveDeferReason.INCOMPATIBLE_CONTINUATION,
            NexaLiveDeferralArbitration.reasonFor(
                NexaLiveDeferralSignals(navigationIncompatible = true),
            ),
        )
    }

    @Test
    fun seedSnapshotContractFailsClosedWithoutNativeLibrary() {
        val direct = ByteBuffer.allocateDirect(40)
        // Closed handle, non-direct buffer, empty buffer, oversized
        // buffer, and out-of-signed-range generation/revision all fail
        // before JNI; a well-formed direct buffer passes the JVM layer.
        assertFalse(
            NexaPortableSeedSnapshotContract.isValid(0L, direct, 2uL, 7uL),
        )
        assertFalse(
            NexaPortableSeedSnapshotContract.isValid(1L, ByteBuffer.allocate(40), 2uL, 7uL),
        )
        assertFalse(
            NexaPortableSeedSnapshotContract.isValid(
                1L, ByteBuffer.allocateDirect(0), 2uL, 7uL,
            ),
        )
        assertFalse(
            NexaPortableSeedSnapshotContract.isValid(
                1L,
                ByteBuffer.allocateDirect(NexaPortableSeedSnapshotContract.MAX_SNAPSHOT_BYTES + 1),
                2uL,
                7uL,
            ),
        )
        assertFalse(
            NexaPortableSeedSnapshotContract.isValid(1L, direct, ULong.MAX_VALUE, 7uL),
        )
        assertFalse(
            NexaPortableSeedSnapshotContract.isValid(1L, direct, 2uL, ULong.MAX_VALUE),
        )
        assertTrue(
            NexaPortableSeedSnapshotContract.isValid(1L, direct, 2uL, 7uL),
        )
    }

    private fun goldenInput() = NexaAotStateHandoffInput(
        context = NexaAotStateHandoffContext(
            appIdentity = "com.example.todo",
            hostId = "ios.todo.4",
            sourceReleaseSequence = 4uL,
            sourceGeneration = 19uL,
            snapshotRevision = 41uL,
            sourceSchemaDigest = ByteArray(32) { 0x11 },
            candidateArtifactDigest = ByteArray(32) { 0x22 },
        ),
        navigationPath = listOf(7u, 8u),
        entries = listOf(
            NexaAotStateEntry(
                identity = NexaAotStateIdentity(
                    appIdentity = "com.example.todo",
                    declarationOwner = 7u,
                    mountedInstance = 23uL,
                    collectionItemKey = NexaCollectionItemKey.StringKey("task-\u03B1"),
                    stateDeclaration = 9u,
                ),
                typeFingerprint = ByteArray(32) { 0xA5.toByte() },
                value = NexaAotStateValue.Record(
                    listOf(
                        NexaAotStateField(1u, NexaAotStateValue.Bool(true)),
                        NexaAotStateField(
                            3u,
                            NexaAotStateValue.Enum(
                                12u,
                                NexaAotStateValue.ListValue(
                                    listOf(
                                        NexaAotStateValue.StringValue("ready"),
                                        NexaAotStateValue.I64(-8),
                                        NexaAotStateValue.F64(1.25),
                                    ),
                                ),
                            ),
                        ),
                    ),
                ),
            ),
        ),
    )

    private fun String.decodeHex(): ByteArray {
        require(length % 2 == 0)
        return ByteArray(length / 2) { index ->
            val high = Character.digit(this[index * 2], 16)
            val low = Character.digit(this[index * 2 + 1], 16)
            ((high shl 4) + low).toByte()
        }
    }

    private companion object {
        // 316 bytes: Rust `handoff()` fixture from aot_state_handoff.rs tests.
        const val HEX = "4e584148010000001001000010000000636f6d2e6578616d706c652e746f646f0a000000696f732e746f646f2e34040000000000000013000000000000001111111111111111111111111111111111111111111111111111111111111111222222222222222222222222222222222222222222222222222222222222222229000000000000000200000007000000080000000100000010000000636f6d2e6578616d706c652e746f646f07000000170000000000000003070000007461736b2dceb109000000a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5080200000001000000010103000000090c0000000107030000000505000000726561647903f8ffffffffffffff04000000000000f43fa58a138681f3a79787732cc4955225a81196cdcccbc1246d34d0e3e2ce13174e"
    }
}
