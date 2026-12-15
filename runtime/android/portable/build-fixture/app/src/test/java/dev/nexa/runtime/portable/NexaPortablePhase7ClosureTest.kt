package dev.nexa.runtime.portable

import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Phase 7 closure JVM mirror (Track 3).
 *
 * Covers the layers a host JVM unit test can reach without a device or
 * the native library, mirroring `crates/nexa-updates/tests/phase7_closure.rs`
 * against the landed Track 1/2 production code:
 *
 * 1. Snapshot seeding contract at JVM-reachable layers: the reconciled
 *    NXVS v2 snapshot (generation 2, revision 7) decodes through the
 *    production `NexaVmStateSnapshotCodec` (token-checked), seeds
 *    `NexaPortableBindingState` via `replaceAll`, and shows the
 *    preserved counter 42 by full identity with the retyped mode reset
 *    to 7 — before any invoke exists at this layer. A revision-mismatched
 *    or tampered snapshot is rejected by the codec's token check and
 *    leaves the previously seeded bindings untouched. The native
 *    `nexa_runtime_seed_state_snapshot_v1` extern itself is exercised
 *    end-to-end in the Rust test; a JVM test cannot load it.
 * 2. Navigation mapping: the production `NexaLiveNavigationMapping`
 *    resolves an NXAH path `[Home, Details]` (DeclarationIds through the
 *    caller-owned registry) to the applied initial path `[Details]`,
 *    rejects a removed declaration as `MissingDeclaration` and a
 *    non-root first route as `RootMismatch`, and the production
 *    `NexaLiveDeferralArbitration` maps incompatibility to
 *    `INCOMPATIBLE_CONTINUATION`. The production NXAH encoder enforces
 *    the bounded route count.
 * 3. Closed-handle behaviour: `NexaPortableUpdateStore(0L)` fails every
 *    Live/import/copy transition closed with `InvalidBuffer` without
 *    touching JNI, `NexaPortableRuntimeHandle.fromNativeHandle(0)` is
 *    null, and Track 1's JVM-pure `NexaPortableSeedSnapshotContract`
 *    rejects closed handles and non-direct/oversized seed buffers
 *    before JNI while admitting a valid direct bounded buffer.
 * 4. Rollout/storage decisions are Rust-only in `nexa-updates`; no
 *    Kotlin production decoder exists for them. This test therefore
 *    pins golden canonical-manifest bytes constructed by mirroring
 *    Track 2's encoding (legacy prefix byte-identical when all
 *    extension fields are default; trailing extension section
 *    `0x01 + flags + rollout% + storage version + migration`), and the
 *    rollout bucket formula recomputed from its SHA-256 construction
 *    (golden bucket 40 for this host cohort, asserted identically in
 *    the Rust test).
 */
class NexaPortablePhase7ClosureTest {

    @Test
    fun seededSnapshotDecodesAndSeedsBindingsWithPreservedCounter() {
        val bytes = nxvs(
            generation = 2uL,
            stateRevision = 7uL,
            records = listOf(
                record(MODE_STATE, fingerprint(1), TAG_I32, i32(7)),
                record(GREETING_STATE, fingerprint(1), TAG_UTF8, utf8("pony")),
                record(COUNTER_STATE, fingerprint(3), TAG_I32, i32(42)),
            ),
        )

        // Token-checked decode: generation/revision expectations enforced.
        val decoded = NexaVmStateSnapshotCodec.decode(bytes, 2uL, 7uL, APP)
        assertEquals(2uL, decoded.generation)
        assertEquals(7uL, decoded.stateRevision)
        val counter = decoded.entries.single { it.identity.stateId == COUNTER_STATE }

        // Pre-seed projection shows the initializer, exactly as a freshly
        // loaded candidate session would before seeding.
        val bindings = NexaPortableBindingState()
        bindings.replaceAll(emptyList(), listOf(counter.copy(value = NexaPortableValue.IntValue(0))))
        assertEquals(NexaPortableValue.IntValue(0), bindings.valueForIdentity(counter.identity))

        // Seeding from the reconciled snapshot lands before any invoke.
        bindings.replaceAll(emptyList(), decoded.entries)
        assertEquals(NexaPortableValue.IntValue(42), bindings.valueForIdentity(counter.identity))
        val byState = decoded.entries.associateBy { it.identity.stateId }
        assertEquals(NexaPortableValue.IntValue(7), byState[MODE_STATE]?.value)
        assertEquals(NexaPortableValue.StringValue("pony"), byState[GREETING_STATE]?.value)
        assertEquals(
            NexaPortableValue.IntValue(42),
            bindings.stateEntry(COUNTER_STATE, OWNER, fingerprint(3), null),
        )

        // Revision-mismatched seed: codec rejects, bindings unchanged.
        assertThrows(NexaVmStateSnapshotCodecException::class.java) {
            NexaVmStateSnapshotCodec.decode(bytes, 2uL, 8uL, APP)
        }
        assertEquals(NexaPortableValue.IntValue(42), bindings.valueForIdentity(counter.identity))

        // Tampered snapshot (generation byte flipped): token check rejects.
        val tampered = bytes.copyOf()
        tampered[20] = (tampered[20].toInt() xor 1).toByte()
        assertThrows(NexaVmStateSnapshotCodecException::class.java) {
            NexaVmStateSnapshotCodec.decode(tampered, 2uL, 7uL, APP)
        }
        assertEquals(NexaPortableValue.IntValue(42), bindings.valueForIdentity(counter.identity))
    }

    @Test
    fun navigationMappingResolvesCandidateRoutesAndRemovedRouteDefers() {
        // Home links to Details via a navigate edge; Details is a leaf.
        val program = NexaPortableAppProgram(
            initialScreen = HOME_SCREEN,
            screens = listOf(
                NexaPortableScreen(
                    HOME_SCREEN,
                    "PonyEffect",
                    NexaPortableNode.ColumnNode(11L, 0f, listOf(NexaPortableNode.NavigateNode(12L, NexaPortableText.Constant("Details"), DETAILS_SCREEN))),
                ),
                NexaPortableScreen(DETAILS_SCREEN, "PonyEffect", NexaPortableNode.TextNode(21L, NexaPortableText.Constant("details"))),
            ),
        )
        val registry = mapOf(HOME_DECLARATION to HOME_SCREEN.toUInt(), DETAILS_DECLARATION to DETAILS_SCREEN.toUInt())
        val path = listOf(HOME_DECLARATION, DETAILS_DECLARATION)
        assertEquals(
            NexaLiveNavigationMappingResult.Applied(listOf(DETAILS_SCREEN)),
            NexaLiveNavigationMapping.map(path, registry, program),
        )
        assertEquals(
            NexaLiveNavigationMappingResult.Applied(emptyList()),
            NexaLiveNavigationMapping.map(listOf(HOME_DECLARATION), registry, program),
        )

        // Removed route: unresolvable declaration, incompatible mapping,
        // and the production arbitration defers Live activation.
        assertEquals(
            NexaLiveNavigationMappingResult.Incompatible(
                NexaLiveNavigationIncompatibility.MissingDeclaration(REMOVED_DECLARATION),
            ),
            NexaLiveNavigationMapping.map(path + REMOVED_DECLARATION, registry, program),
        )
        assertEquals(
            NexaLiveNavigationMappingResult.Incompatible(
                NexaLiveNavigationIncompatibility.RootMismatch(HOME_SCREEN, DETAILS_SCREEN),
            ),
            NexaLiveNavigationMapping.map(listOf(DETAILS_DECLARATION, HOME_DECLARATION), registry, program),
        )
        assertEquals(
            NexaPortableLiveDeferReason.INCOMPATIBLE_CONTINUATION,
            NexaLiveDeferralArbitration.reasonFor(
                NexaLiveDeferralSignals(navigationIncompatible = true),
            ),
        )
        assertEquals(
            NexaPortableLiveDeferReason.PERSISTENT_MIGRATION_NOT_ROLLBACK_SAFE,
            NexaLiveDeferralArbitration.reasonFor(
                NexaLiveDeferralSignals(persistentMigrationNotRollbackSafe = true),
            ),
        )
        assertEquals(
            NexaPortableLiveDeferReason.SAFE,
            NexaLiveDeferralArbitration.reasonFor(NexaLiveDeferralSignals()),
        )

        // Production NXAH encoder: bounded navigation route count.
        val input = minimalHandoffInput()
        val encoded = NexaAotStateHandoff.encode(input.copy(navigationPath = listOf(HOME_DECLARATION, DETAILS_DECLARATION)))
        assertTrue(encoded.startsWith(byteArrayOf(0x4E, 0x58, 0x41, 0x48)))
        assertTrue(encoded.contentEquals(NexaAotStateHandoff.encode(input.copy(navigationPath = listOf(HOME_DECLARATION, DETAILS_DECLARATION)))))
        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoff.encode(
                input.copy(navigationPath = List(NexaAotStateHandoffPreflight.MAX_NAVIGATION_ROUTES + 1) { HOME_DECLARATION }),
            )
        }
    }

    @Test
    fun closedNativeHandlesFailClosedWithoutLoadingNativeLibrary() {
        val store = NexaPortableUpdateStore(0L)
        assertEquals(
            NexaPortableUpdateStoreResult.InvalidBuffer,
            store.prepareLive(NexaPortableLiveDeferReason.SAFE),
        )
        assertEquals(NexaPortableUpdateStoreResult.InvalidBuffer, store.commitLive(1uL))
        assertEquals(
            NexaPortableUpdateStoreResult.InvalidBuffer,
            store.importAotHandoff(
                ByteBuffer.allocateDirect(4),
                1uL,
                1uL,
                7uL,
                ByteBuffer.allocateDirect(32),
            ),
        )
        assertEquals(
            NexaPortableUpdateStoreResult.InvalidBuffer,
            store.copyAotHandoffSnapshot(1uL),
        )
        store.close()

        assertNull(NexaPortableRuntimeHandle.fromNativeHandle(0L))

        // JVM-pure seed contract (Track 1): closed handle, non-direct or
        // oversized buffers fail closed before any JNI; a valid direct
        // bounded snapshot with a live handle passes the pre-JNI gate.
        assertTrue(!NexaPortableSeedSnapshotContract.isValid(0L, ByteBuffer.allocateDirect(40), 2uL, 7uL))
        assertTrue(!NexaPortableSeedSnapshotContract.isValid(1L, ByteBuffer.allocate(40), 2uL, 7uL))
        assertTrue(!NexaPortableSeedSnapshotContract.isValid(1L, ByteBuffer.allocateDirect(NexaPortableSeedSnapshotContract.MAX_SNAPSHOT_BYTES + 1), 2uL, 7uL))
        assertTrue(NexaPortableSeedSnapshotContract.isValid(1L, ByteBuffer.allocateDirect(40), 2uL, 7uL))
    }

    @Test
    fun goldenManifestBytesMirrorTrack2CanonicalEncoding() {
        // Legacy form: every extension field default -> no trailing
        // section; bytes end at the capability count.
        val legacy = canonicalManifest(rolloutPercent = null, storageVersion = 0uL, migration = Migration.None)
        assertEquals(LEGACY_PREFIX_BYTES, legacy.size)
        assertEquals(0x4E, legacy[0].toInt()) // 'N' of NXB-MANIFEST
        assertTrue(legacy.copyOfRange(legacy.size - 4, legacy.size).contentEquals(byteArrayOf(0, 0, 0, 0)))

        // Full extension: tag 0x01, flags rollout|storage|migration,
        // percent 25, version 3 (u64 LE), MigratableFrom tag 1 + from 1.
        val extended = canonicalManifest(rolloutPercent = 25, storageVersion = 3uL, migration = Migration.From(1uL))
        val expectedTail = byteArrayOf(
            0x01, 0x07, 25,
            3, 0, 0, 0, 0, 0, 0, 0,
            1, 1, 0, 0, 0, 0, 0, 0, 0,
        )
        assertEquals(LEGACY_PREFIX_BYTES + expectedTail.size, extended.size)
        assertTrue(extended.copyOfRange(extended.size - expectedTail.size, extended.size).contentEquals(expectedTail))
        assertTrue(extended.copyOfRange(0, LEGACY_PREFIX_BYTES).contentEquals(legacy))

        // ResetRequired extension: flags storage|migration, no rollout.
        val reset = canonicalManifest(rolloutPercent = null, storageVersion = 5uL, migration = Migration.Reset)
        val resetTail = byteArrayOf(0x01, 0x06, 5, 0, 0, 0, 0, 0, 0, 0, 2)
        assertTrue(reset.copyOfRange(reset.size - resetTail.size, reset.size).contentEquals(resetTail))
    }

    @Test
    fun rolloutBucketFormulaMatchesRustGoldenCohort() {
        // SHA-256("NEXA-OTA-ROLLOUT-V1\0" || host || \0 || app || \0 ||
        // channel || \0 || release LE), first 8 bytes LE u64 mod 100.
        val digest = MessageDigest.getInstance("SHA-256")
        digest.update("NEXA-OTA-ROLLOUT-V1\u0000".encodeToByteArray())
        digest.update(HOST.encodeToByteArray())
        digest.update(0)
        digest.update(APP.encodeToByteArray())
        digest.update(0)
        digest.update(CHANNEL.encodeToByteArray())
        digest.update(0)
        digest.update(le64(2uL))
        val bucket = (ByteBuffer.wrap(digest.digest()).order(ByteOrder.LITTLE_ENDIAN).long.toULong() % 100uL).toInt()
        assertEquals(HOST_BUCKET, bucket)
        // rollout_admits(bucket, percent) == bucket < percent (clamped).
        fun admits(percent: Int) = bucket < minOf(percent, 100)
        assertTrue(!admits(0))
        assertTrue(!admits(bucket))
        assertTrue(admits(bucket + 1))
        assertTrue(admits(100))
    }

    // -- Fixture -------------------------------------------------------------

    private sealed interface Migration {
        data object None : Migration
        data class From(val version: ULong) : Migration
        data object Reset : Migration
    }

    private fun minimalHandoffInput(): NexaAotStateHandoffInput {
        val context = NexaAotStateHandoffContext(
            appIdentity = APP,
            hostId = HOST,
            sourceReleaseSequence = 1uL,
            sourceGeneration = 1uL,
            snapshotRevision = 7uL,
            sourceSchemaDigest = ByteArray(32) { 0x30 },
            candidateArtifactDigest = ByteArray(32) { 0xBD.toByte() },
        )
        val counter = NexaAotStateEntry(
            NexaAotStateIdentity(APP, OWNER, 0uL, null, COUNTER_STATE),
            fingerprint(3),
            NexaAotStateValue.I32(42),
        )
        return NexaAotStateHandoffInput(context, listOf(HOME_DECLARATION), listOf(counter))
    }

    /** Mirrors `BundleManifest::canonical_bytes` in nexa-updates (Track 2). */
    private fun canonicalManifest(rolloutPercent: Int?, storageVersion: ULong, migration: Migration): ByteArray {
        val out = ByteArrayOutputStream()
        fun u16(v: Int) { out.write(le16(v)) }
        fun u32(v: UInt) { out.write(le32(v)) }
        fun u64(v: ULong) { out.write(le64(v)) }
        fun str(s: String) {
            val bytes = s.encodeToByteArray()
            u16(bytes.size)
            out.write(bytes)
        }
        out.write("NXB-MANIFEST\u0000".encodeToByteArray())
        u16(1) // schema_version
        str(APP)
        out.write(1) // platform: iOS
        str(CHANNEL)
        str(HOST)
        out.write(1) // runtime platform: iOS
        u32(6u) // vm_abi
        u16(1) // render_contract
        u16(1) // bytecode major
        u16(0) // bytecode minor
        u64(2uL) // release_sequence
        out.write(2) // activation: Live
        u64(64uL) // program artifact size
        out.write(ByteArray(32) { 0x02 }) // program artifact digest
        u32(0u) // sections
        u32(0u) // resources
        u32(0u) // required capabilities
        if (rolloutPercent != null || storageVersion != 0uL || migration != Migration.None) {
            var flags = 0
            if (rolloutPercent != null) flags = flags or 0x01
            if (storageVersion != 0uL) flags = flags or 0x02
            if (migration != Migration.None) flags = flags or 0x04
            out.write(0x01)
            out.write(flags)
            if (rolloutPercent != null) out.write(rolloutPercent)
            if (storageVersion != 0uL) u64(storageVersion)
            when (migration) {
                is Migration.From -> {
                    out.write(1)
                    u64(migration.version)
                }
                Migration.Reset -> out.write(2)
                Migration.None -> Unit
            }
        }
        return out.toByteArray()
    }

    private fun nxvs(generation: ULong, stateRevision: ULong, records: List<ByteArray>): ByteArray {
        val out = ByteArrayOutputStream()
        out.write("NXVS".encodeToByteArray())
        out.write(le16(2))
        out.write(le16(0))
        out.write(le32(40u))
        out.write(le32(0u))
        out.write(le64(generation))
        out.write(le64(stateRevision))
        out.write(le32(records.size.toUInt()))
        out.write(le32(0u))
        records.forEach(out::write)
        val bytes = out.toByteArray()
        ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).putInt(36, bytes.size)
        return bytes
    }

    private fun record(stateId: UInt, fingerprint: ByteArray, tag: Int, payload: ByteArray): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(le32(stateId))
        out.write(le32(OWNER))
        out.write(le64(0uL))
        out.write(0)
        val app = APP.encodeToByteArray()
        out.write(le32(app.size.toUInt()))
        out.write(app)
        out.write(fingerprint)
        out.write(tag)
        out.write(byteArrayOf(0, 0, 0))
        out.write(le32(payload.size.toUInt()))
        out.write(payload)
        return out.toByteArray()
    }

    private fun i32(value: Int): ByteArray =
        ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value).array()

    private fun utf8(value: String): ByteArray = value.encodeToByteArray()

    private fun le16(value: Int): ByteArray =
        ByteBuffer.allocate(2).order(ByteOrder.LITTLE_ENDIAN).putShort(value.toShort()).array()

    private fun le32(value: UInt): ByteArray =
        ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value.toInt()).array()

    private fun le64(value: ULong): ByteArray =
        ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(value.toLong()).array()

    private fun fingerprint(byte: Int) = ByteArray(32) { byte.toByte() }

    private fun ByteArray.startsWith(prefix: ByteArray): Boolean =
        size >= prefix.size && copyOfRange(0, prefix.size).contentEquals(prefix)

    private companion object {
        const val APP = "PonyEffect"
        const val HOST = "ios.pony-effect"
        const val CHANNEL = "production"
        const val HOST_BUCKET = 40
        val OWNER = 2593360318u
        val COUNTER_STATE = 3313369903u
        val MODE_STATE = 1565591966u
        val GREETING_STATE = 2471066402u
        val HOME_DECLARATION = 2436780285u
        // The declaration registry is caller-owned (compact .nxb does not
        // embed it); these fixture keys stand in for the compiler-derived
        // Home/Details declaration ids the Rust/iOS proofs compute.
        val DETAILS_DECLARATION = 1038752210u
        val REMOVED_DECLARATION = 0xDEADBEEFu
        const val HOME_SCREEN = 10L
        const val DETAILS_SCREEN = 20L

        const val TAG_I32 = 2
        const val TAG_UTF8 = 6

        // "NXB-MANIFEST\0"(13) + schema u16(2) + str(app: 2+10) +
        // platform(1) + str(channel: 2+10) + str(host: 2+15) + platform(1)
        // + vm_abi u32(4) + render u16(2) + major u16(2) + minor u16(2)
        // + seq u64(8) + activation(1) + artifact(8+32) + counts(4*3).
        const val LEGACY_PREFIX_BYTES = 13 + 2 + 12 + 1 + 12 + 17 + 1 + 4 + 2 + 2 + 2 + 8 + 1 + 40 + 12
    }
}
