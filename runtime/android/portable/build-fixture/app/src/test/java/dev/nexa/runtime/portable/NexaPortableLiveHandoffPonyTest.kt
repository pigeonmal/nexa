package dev.nexa.runtime.portable

import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/**
 * Phase 7 full-.nx OTA "pony-effect" JVM mirror (Track 2).
 *
 * The scenario is proven end-to-end against the real Rust store/receiver in
 * `crates/nexa-updates/tests/pony_effect_live_ota.rs` (same fixture: app
 * `PonyEffect`, counter identity, fingerprints, navigation path, catalog
 * keys, resource ids, image bytes). This JVM test covers the layers a host
 * JVM unit test can reach without a device or the native library:
 *
 * 1. The production Kotlin NXAH v1 encoder (`NexaAotStateHandoff.encode`)
 *    is byte-identical to the Rust golden envelope from the Rust e2e.
 * 2. Corrupted handoff inputs are rejected before any bytes are produced,
 *    and a byte-flipped golden envelope fails the domain-separated SHA-256
 *    digest check the Rust receiver applies (`DigestMismatch`).
 * 3. The reconciled NXVS v2 snapshot the FFI stages after a successful
 *    import (generation = candidate release sequence 2, state_revision =
 *    handoff revision 7) decodes through the production snapshot codec with
 *    the preserved counter (42), the fingerprint-changed mode reset to its
 *    candidate initializer (7), and the new greeting slot initialized.
 * 4. Candidate strings/theme catalogs and the pony image resolve through
 *    the artifact-scoped catalog validator and installer at the exact
 *    `resource-<id>` keys the compiled candidate program declares, while
 *    the empty baseline set resolves none of them (rollback isolation).
 *
 * The Android `NexaPortableUpdateStore.importAotHandoff` /
 * `copyAotHandoffSnapshot` JNI wrappers exist (Track 1), but a host JVM
 * unit test cannot load the native library and `NexaPortableRuntimeSession`
 * requires a live native handle, so the store-level import + session swap
 * sequence itself stays instrumented/native-only, exactly as in
 * `NexaPortableRestartRecoveryTest`. The closed-handle contract below
 * proves import/copy/Live transitions fail closed without touching JNI.
 */
class NexaPortableLiveHandoffPonyTest {
    @get:Rule
    val temporaryFolder = TemporaryFolder()

    @Test
    fun encoderMatchesRustGoldenEnvelopeByteForByte() {
        val encoded = NexaAotStateHandoff.encode(ponyHandoffInput())
        assertArrayEquals(GOLDEN_NXAH, encoded)
        assertTrue(encoded.startsWith(byteArrayOf(0x4E, 0x58, 0x41, 0x48)))
    }

    @Test
    fun corruptedHandoffInputsAreRejectedBeforeEncoding() {
        val input = ponyHandoffInput()

        // Duplicate full identity.
        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoff.encode(input.copy(entries = listOf(input.entries[0], input.entries[0])))
        }
        // Foreign app identity.
        val foreign = input.entries[0].copy(
            identity = input.entries[0].identity.copy(appIdentity = "dev.attacker"),
        )
        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoff.encode(input.copy(entries = listOf(foreign, input.entries[1])))
        }
        // Truncated type fingerprint.
        val badFingerprint = input.entries[0].copy(typeFingerprint = ByteArray(31))
        assertThrows(IllegalArgumentException::class.java) {
            NexaAotStateHandoff.encode(input.copy(entries = listOf(badFingerprint, input.entries[1])))
        }
    }

    @Test
    fun tamperedGoldenBytesFailTheReceiverDigestCheck() {
        val tampered = GOLDEN_NXAH.copyOf()
        tampered[20] = (tampered[20].toInt() xor 1).toByte()
        assertTrue("tampered envelope must fail the NXAH digest check", !digestMatches(tampered))
        assertTrue("untampered golden envelope must pass its own digest check", digestMatches(GOLDEN_NXAH))
    }

    @Test
    fun reconciledSnapshotDecodesPreservedCounterResetModeAndNewGreeting() {
        // Records must be sorted by full v2 identity; with one app/owner the
        // state declaration id orders them: mode < greeting < counter.
        val bytes = nxvs(
            generation = 2uL,
            stateRevision = 7uL,
            records = listOf(
                record(MODE_STATE, fingerprint(3), TAG_I32, i32(7)),
                record(GREETING_STATE, fingerprint(1), TAG_UTF8, utf8("pony")),
                record(COUNTER_STATE, fingerprint(3), TAG_I32, i32(42)),
            ),
        )

        val decoded = NexaVmStateSnapshotCodec.decode(bytes, 2uL, 7uL, APP)
        assertEquals(2, decoded.majorVersion)
        assertEquals(2uL, decoded.generation)
        assertEquals(7uL, decoded.stateRevision)
        val byState = decoded.entries.associateBy { it.identity.stateId }
        assertEquals(NexaPortableValue.IntValue(42), byState[COUNTER_STATE]?.value)
        assertEquals(NexaPortableValue.IntValue(7), byState[MODE_STATE]?.value)
        assertEquals(NexaPortableValue.StringValue("pony"), byState[GREETING_STATE]?.value)
        assertTrue(byState[COUNTER_STATE]?.typeFingerprint?.contentEquals(fingerprint(3)) == true)
        assertTrue(byState[GREETING_STATE]?.typeFingerprint?.contentEquals(fingerprint(1)) == true)
        assertTrue(
            decoded.entries.all {
                it.identity.app == APP && it.identity.declarationOwner == OWNER && it.identity.mountedInstance == 0uL
            },
        )
    }

    @Test
    fun candidateCatalogsAndImageResolveOnlyInCandidateSet() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val image = ponyPng()
        val strings = """{"format":1,"kind":"strings","locale":"en","entries":{"greeting":"Welcome to the pony show"}}"""
            .encodeToByteArray()
        val theme = """{"format":1,"kind":"theme","name":"default","tokens":{"color.primary":"#ff2d95"}}"""
            .encodeToByteArray()
        val descriptors = mapOf(
            IMAGE_KEY to descriptor(IMAGE_MEDIA, image),
            STRINGS_KEY to descriptor(STRINGS_MEDIA, strings),
            THEME_KEY to descriptor(THEME_MEDIA, theme),
        )
        val resources = listOf(
            NexaPortableResource(IMAGE_KEY, image),
            NexaPortableResource(STRINGS_KEY, strings),
            NexaPortableResource(THEME_KEY, theme),
        )

        val candidateDigest = digest(2)
        val catalogs = validateNexaPortableContentCatalogs(candidateDigest, descriptors, resources)
        assertEquals("Welcome to the pony show", catalogs?.localizedText("greeting", "compiled fallback"))
        assertEquals("#ff2d95", catalogs?.themeValue("color.primary"))

        val decoded = NexaPortableResourceFrame.decode(ByteBuffer.wrap(frame(resources)))
        assertTrue(decoded is NexaPortableResourceFrameResult.Decoded)
        val installed = (NexaPortableResourceInstaller.install(
            root,
            candidateDigest,
            (decoded as NexaPortableResourceFrameResult.Decoded).resources,
        ) as NexaPortableResourceInstallResult.Installed).resources
        assertArrayEquals(image, installed.open(IMAGE_KEY)?.use { it.readBytes() })
        assertEquals(setOf(IMAGE_KEY, STRINGS_KEY, THEME_KEY), installed.identifiers)

        // Rollback isolation: the empty baseline set resolves no candidate
        // resource, and a descriptor mismatch rejects the candidate set.
        val baseline = (NexaPortableResourceInstaller.install(root, digest(1), emptyList())
            as NexaPortableResourceInstallResult.Installed).resources
        assertNull(baseline.file(IMAGE_KEY))
        assertNull(baseline.open(STRINGS_KEY))
        val wrongDigest = descriptors + (STRINGS_KEY to NexaPortableResourceDescriptor(STRINGS_MEDIA, strings.size.toULong(), ByteArray(32)))
        assertNull(validateNexaPortableContentCatalogs(digest(3), wrongDigest, resources))
    }

    @Test
    fun closedStoreHandleRejectsLiveTransitionsWithoutNativeBindings() {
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
    }

    // -- Fixture -------------------------------------------------------------

    private fun ponyHandoffInput(): NexaAotStateHandoffInput {
        val context = NexaAotStateHandoffContext(
            appIdentity = APP,
            // The Rust e2e golden envelope was produced under this exact
            // context; a generated Android host substitutes its own host id
            // from its store configuration. Wire parity is what is pinned.
            hostId = HOST,
            sourceReleaseSequence = 1uL,
            sourceGeneration = 1uL,
            snapshotRevision = 7uL,
            sourceSchemaDigest = hex("30998b3a8abbf5450b2037ea2604a1964ba9cf19c4ff7cdbf2db13c761bbb04d"),
            candidateArtifactDigest = hex("bd49f3494fba0ceb7ce3211d6f894419a832c15fe5adedbc9e5b0d74cf65ed83"),
        )
        val counter = NexaAotStateEntry(
            NexaAotStateIdentity(APP, OWNER, 0uL, null, COUNTER_STATE),
            fingerprint(3),
            NexaAotStateValue.I32(42),
        )
        val mode = NexaAotStateEntry(
            NexaAotStateIdentity(APP, OWNER, 0uL, null, MODE_STATE),
            fingerprint(1),
            NexaAotStateValue.StringValue("before-live-mode"),
        )
        return NexaAotStateHandoffInput(context, listOf(HOME_DECLARATION), listOf(counter, mode))
    }

    private fun digestMatches(envelope: ByteArray): Boolean {
        val digest = MessageDigest.getInstance("SHA-256")
        digest.update("NEXA-AOT-STATE-HANDOFF-V1\u0000".encodeToByteArray())
        digest.update(envelope, 0, envelope.size - 32)
        return digest.digest().contentEquals(envelope.copyOfRange(envelope.size - 32, envelope.size))
    }

    private fun ponyPng(): ByteArray {
        val bytes = ByteArray(4096) { index -> (0x77 + (index % 251)).toByte() }
        byteArrayOf(0x89.toByte(), 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a)
            .copyInto(bytes, 0)
        return bytes
    }

    private fun frame(resources: List<NexaPortableResource>): ByteArray {
        val entries = resources.sortedBy { it.identifier }.map { it.identifier.encodeToByteArray() to it.bytes }
        val totalLength = 16 + entries.sumOf { 44 + it.first.size + it.second.size }
        return ByteBuffer.allocate(totalLength).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("NXRS".encodeToByteArray())
            putShort(1)
            putShort(0)
            putInt(entries.size)
            putInt(totalLength)
            entries.forEach { (identifier, payload) ->
                putShort(identifier.size.toShort())
                putShort(0)
                putLong(payload.size.toLong())
                put(MessageDigest.getInstance("SHA-256").digest(payload))
                put(identifier)
                put(payload)
            }
        }.array()
    }

    private fun descriptor(media: String, bytes: ByteArray) =
        NexaPortableResourceDescriptor(media, bytes.size.toULong(), sha(bytes))

    private fun sha(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes)

    private fun digest(seed: Int) = ByteArray(32) { (seed + it).toByte() }

    private fun fingerprint(byte: Int) = ByteArray(32) { byte.toByte() }

    private fun hex(text: String): ByteArray =
        ByteArray(text.length / 2) { text.substring(it * 2, it * 2 + 2).toInt(16).toByte() }

    // NXVS v2 builder (canonical records only), mirroring the Rust encoder
    // the FFI uses to stage the reconciled snapshot.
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

    private fun i32(value: Int): ByteArray = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value).array()

    // Outer NXVS scalar payloads are raw (the record header already carries
    // the payload length); only composite inner strings are length-prefixed.
    private fun utf8(value: String): ByteArray = value.encodeToByteArray()

    private fun le16(value: Int): ByteArray =
        ByteBuffer.allocate(2).order(ByteOrder.LITTLE_ENDIAN).putShort(value.toShort()).array()

    private fun le32(value: UInt): ByteArray =
        ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value.toInt()).array()

    private fun le64(value: ULong): ByteArray =
        ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putLong(value.toLong()).array()

    private fun ByteArray.startsWith(prefix: ByteArray): Boolean =
        size >= prefix.size && copyOfRange(0, prefix.size).contentEquals(prefix)

    private companion object {
        const val APP = "PonyEffect"
        const val HOST = "ios.pony-effect"
        val OWNER = 2593360318u
        val COUNTER_STATE = 3313369903u
        val MODE_STATE = 1565591966u
        val GREETING_STATE = 2471066402u
        val HOME_DECLARATION = 2436780285u

        const val IMAGE_KEY = "resource-759944457"
        const val STRINGS_KEY = "resource-411970223"
        const val THEME_KEY = "resource-202807059"
        const val IMAGE_MEDIA = "image/png"
        const val STRINGS_MEDIA = "application/x-nexa-strings+json"
        const val THEME_MEDIA = "application/x-nexa-theme+json"
        const val TAG_I32 = 2
        const val TAG_UTF8 = 6

        // Golden NXAH v1 envelope from crates/nexa-updates/tests/pony_effect_live_ota.rs
        // (AotStateHandoff::encode of ponyHandoffInput()).
        val GOLDEN_NXAH: ByteArray = (
                "4e584148010000001d0100000a000000506f6e794566666563740f000000696f732e706f6e792d656666656374010000" +
                "0000000000010000000000000030998b3a8abbf5450b2037ea2604a1964ba9cf19c4ff7cdbf2db13c761bbb04dbd49f3" +
                "494fba0ceb7ce3211d6f894419a832c15fe5adedbc9e5b0d74cf65ed83070000000000000001000000fd503e91020000" +
                "000a000000506f6e79456666656374be89939a0000000000000000009e09515d01010101010101010101010101010101" +
                "0101010101010101010101010101010105100000006265666f72652d6c6976652d6d6f64650a000000506f6e79456666" +
                "656374be89939a0000000000000000002f037ec503030303030303030303030303030303030303030303030303030303" +
                "03030303022a0000001c7079360b3b74d1a1e94e055e36b366778cc05c3398460ee28673cb8112f735"
            )
            .chunked(2).map { it.toInt(16).toByte() }.toByteArray()
    }
}
