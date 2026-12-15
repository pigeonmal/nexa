package dev.nexa.runtime.portable

import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class NexaPortableContentCatalogResolverTest {
    @get:Rule
    val temporaryFolder = TemporaryFolder()

    private val minimalPng = byteArrayOf(
        0x89.toByte(), 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
        0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae.toByte(), 0x42, 0x60, 0x82.toByte(),
    )
    private val minimalJpeg = byteArrayOf(0xff.toByte(), 0xd8.toByte(), 0xff.toByte(), 0xd9.toByte())
    private val minimalWebp = "RIFF\u0004\u0000\u0000\u0000WEBP".toByteArray(Charsets.ISO_8859_1)

    @Test
    fun parsesBoundedStringAndThemeCatalogsWithEscapes() {
        val strings = """{"format":1,"kind":"strings","locale":"en","entries":{"hello":"Hello \"world\"","emoji":"\uD83D\uDE00"}}"""
        val parsed = parse("resource-11", STRINGS_MEDIA, strings)
        assertEquals("en", parsed.qualifier)
        assertEquals(NexaPortableContentKind.STRINGS, parsed.kind)
        assertEquals("Hello \"world\"", parsed.entries["hello"])
        assertEquals("\uD83D\uDE00", parsed.entries["emoji"])

        val theme = """{"format":1,"kind":"theme","name":"default","tokens":{"color.primary":"#112233"}}"""
        val parsedTheme = parse("resource-12", THEME_MEDIA, theme)
        assertEquals("default", parsedTheme.qualifier)
        assertEquals("#112233", parsedTheme.entries["color.primary"])
    }

    @Test
    fun rejectsMalformedDuplicateOversizedAndWrongKindCatalogs() {
        fun rejected(bytes: ByteArray, media: String = STRINGS_MEDIA) =
            NexaPortableContentCatalogParser.parse("resource-11", media, bytes)

        assertEquals(
            NexaPortableContentCatalogError.DUPLICATE_KEY,
            (rejected("""{"format":1,"kind":"strings","locale":"en","entries":{"a":"1","a":"2"}}""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.DUPLICATE_KEY,
            (rejected("""{"format":1,"format":1,"kind":"strings","locale":"en","entries":{"a":"1"}}""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.WRONG_KIND,
            (rejected("""{"format":1,"kind":"theme","name":"x","tokens":{"a":"b"}}""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD,
            (rejected("""{"format":2,"kind":"strings","locale":"en","entries":{"a":"1"}}""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD,
            (rejected("""{"format":1,"kind":"strings","locale":"en","entries":{"a":"1"},"extra":true}""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.MALFORMED_JSON,
            (rejected("""{"format":1,"kind":"strings","locale":"en","entries":{"a":"1"}} trailing""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.MALFORMED_JSON,
            (rejected("""{"format":1,"kind":"strings","locale":"en","entries":{"a":1}}""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.EMPTY_ENTRIES,
            (rejected("""{"format":1,"kind":"strings","locale":"en","entries":{}}""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.OVERSIZED,
            (rejected(ByteArray(NEXA_PORTABLE_MAX_CONTENT_CATALOG_BYTES + 1)) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.INVALID_UTF8,
            (rejected(byteArrayOf(0xff.toByte(), 0xfe.toByte())) as NexaPortableContentCatalogResult.Rejected).error,
        )
        val longKey = "k".repeat(NEXA_PORTABLE_MAX_CONTENT_CATALOG_KEY_BYTES + 1)
        assertEquals(
            NexaPortableContentCatalogError.KEY_LIMIT,
            (rejected("""{"format":1,"kind":"strings","locale":"en","entries":{"$longKey":"v"}}""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        val longValue = "v".repeat(NEXA_PORTABLE_MAX_CONTENT_CATALOG_VALUE_BYTES + 1)
        assertEquals(
            NexaPortableContentCatalogError.VALUE_LIMIT,
            (rejected("""{"format":1,"kind":"strings","locale":"en","entries":{"a":"$longValue"}}""".encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        val many = buildString {
            append("""{"format":1,"kind":"strings","locale":"en","entries":{""")
            for (index in 0 until NEXA_PORTABLE_MAX_CONTENT_CATALOG_ENTRIES + 1) {
                if (index > 0) append(',')
                append("\"k$index\":\"v\"")
            }
            append("}}")
        }
        assertEquals(
            NexaPortableContentCatalogError.ENTRY_LIMIT,
            (rejected(many.encodeToByteArray()) as NexaPortableContentCatalogResult.Rejected).error,
        )
        assertEquals(
            NexaPortableContentCatalogError.UNSUPPORTED_MEDIA_TYPE,
            (rejected("a".encodeToByteArray(), "application/octet-stream") as NexaPortableContentCatalogResult.Rejected).error,
        )
    }

    @Test
    fun validatesCatalogSetAgainstDescriptorsAndScopesByArtifact() {
        val enBytes = """{"format":1,"kind":"strings","locale":"en","entries":{"hello":"Hello"}}""".encodeToByteArray()
        val descriptors = mapOf("resource-11" to descriptor(STRINGS_MEDIA, enBytes))
        val resources = listOf(NexaPortableResource("resource-11", enBytes))

        val set = validateNexaPortableContentCatalogs(digest(1), descriptors, resources)
        assertEquals(setOf("resource-11"), set?.identifiers)
        assertEquals("Hello", set?.value("resource-11", "hello"))
        assertEquals(digestHex(1), set?.artifactDigest)
        assertNull(set?.value("resource-11", "missing"))

        // Digest or length mismatch against the descriptor rejects the set.
        val wrongDigest = mapOf(
            "resource-11" to NexaPortableResourceDescriptor(STRINGS_MEDIA, enBytes.size.toULong(), ByteArray(32)),
        )
        assertNull(validateNexaPortableContentCatalogs(digest(1), wrongDigest, resources))
        val wrongLength = mapOf(
            "resource-11" to NexaPortableResourceDescriptor(STRINGS_MEDIA, (enBytes.size + 1).toULong(), sha(enBytes)),
        )
        assertNull(validateNexaPortableContentCatalogs(digest(1), wrongLength, resources))
        // Malformed catalog bytes reject even with a matching descriptor.
        val badBytes = "not json".encodeToByteArray()
        assertNull(
            validateNexaPortableContentCatalogs(
                digest(1),
                mapOf("resource-11" to descriptor(STRINGS_MEDIA, badBytes)),
                listOf(NexaPortableResource("resource-11", badBytes)),
            ),
        )
        // Duplicate frame identifiers reject.
        assertNull(
            validateNexaPortableContentCatalogs(digest(1), descriptors, resources + resources),
        )
    }

    @Test
    fun jpegWebpAndPngBytesFlowThroughFrameInstallAndResolverLookup() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val entries = listOf(
            "resource-7" to minimalPng,
            "resource-8" to minimalJpeg,
            "resource-9" to minimalWebp,
        )
        val decoded = NexaPortableResourceFrame.decode(ByteBuffer.wrap(frame(entries)))
        assertTrue(decoded is NexaPortableResourceFrameResult.Decoded)
        val resources = (decoded as NexaPortableResourceFrameResult.Decoded).resources

        val installed = (NexaPortableResourceInstaller.install(root, digest(7), resources)
            as NexaPortableResourceInstallResult.Installed).resources
        for ((identifier, bytes) in entries) {
            assertArrayEquals(bytes, installed.open(identifier)?.use { it.readBytes() })
        }
        assertNull(installed.file("resource-999"))
    }

    @Test
    fun contentOnlyCandidateInstallsPerArtifactAndMalformedCandidateLeavesBaselineUntouched() {
        val root = File(temporaryFolder.root, "nexa-resources")
        val enBytes = """{"format":1,"kind":"strings","locale":"en","entries":{"hello":"Hello"}}""".encodeToByteArray()
        val frBytes = """{"format":1,"kind":"strings","locale":"fr","entries":{"hello":"Bonjour"}}""".encodeToByteArray()
        val baselineDescriptors = mapOf("resource-11" to descriptor(STRINGS_MEDIA, enBytes))
        val candidateDescriptors = mapOf("resource-11" to descriptor(STRINGS_MEDIA, frBytes))

        val baseline = installed(root, 1, NexaPortableResource("resource-11", enBytes))
        val baselineSet = validateNexaPortableContentCatalogs(digest(1), baselineDescriptors, listOf(NexaPortableResource("resource-11", enBytes)))
        assertEquals("Hello", baselineSet?.value("resource-11", "hello"))

        // Same program/descriptor id, changed catalog bytes -> new artifact set.
        val candidate = installed(root, 2, NexaPortableResource("resource-11", frBytes))
        val candidateSet = validateNexaPortableContentCatalogs(digest(2), candidateDescriptors, listOf(NexaPortableResource("resource-11", frBytes)))
        assertEquals("Bonjour", candidateSet?.value("resource-11", "hello"))
        assertArrayEquals(enBytes, baseline.open("resource-11")?.use { it.readBytes() })
        assertArrayEquals(frBytes, candidate.open("resource-11")?.use { it.readBytes() })

        // A malformed candidate catalog validates to null (bootstrap rejects
        // and rolls back) and the baseline files stay byte-identical.
        val badBytes = """{"format":1,"kind":"strings","locale":"en","entries":{"hello":}}""".encodeToByteArray()
        assertNull(
            validateNexaPortableContentCatalogs(
                digest(3),
                mapOf("resource-11" to descriptor(STRINGS_MEDIA, badBytes)),
                listOf(NexaPortableResource("resource-11", badBytes)),
            ),
        )
        assertArrayEquals(enBytes, baseline.open("resource-11")?.use { it.readBytes() })
    }

    @Test
    fun resolvesStringsAndThemeThroughArtifactScopedSetWithFallback() {
        val enBytes = """{"format":1,"kind":"strings","locale":"en","entries":{"hello":"Hello"}}""".encodeToByteArray()
        val frBytes = """{"format":1,"kind":"strings","locale":"fr","entries":{"hello":"Bonjour"}}""".encodeToByteArray()
        val themeBytes = """{"format":1,"kind":"theme","name":"default","tokens":{"color.primary":"#112233","color.placeholder":"#44556680"}}""".encodeToByteArray()
        fun mixedSet(digestSeed: Int, strings: ByteArray) = validateNexaPortableContentCatalogs(
            digest(digestSeed),
            mapOf(
                "resource-11" to descriptor(STRINGS_MEDIA, strings),
                "resource-12" to descriptor(THEME_MEDIA, themeBytes),
            ),
            listOf(
                NexaPortableResource("resource-11", strings),
                NexaPortableResource("resource-12", themeBytes),
            ),
        )

        val baseline = mixedSet(1, enBytes)
        assertEquals("Hello", baseline?.stringValue("hello"))
        assertEquals("Hello", baseline?.localizedText("hello", "hello"))
        // Absent key -> compiled constant fallback; absent token -> fallback.
        assertEquals("absent", baseline?.localizedText("absent", "absent"))
        assertEquals("#112233", baseline?.themeValue("color.primary"))
        assertEquals("#000000", baseline?.themeToken("color.missing", "#000000"))
        assertEquals(
            NexaPortableThemeColor(0x11, 0x22, 0x33),
            baseline?.themeColor("color.primary"),
        )
        assertEquals(
            NexaPortableThemeColor(0x44, 0x55, 0x66, 0x80),
            baseline?.themeColor("color.placeholder"),
        )
        assertNull(baseline?.themeColor("color.missing"))
        assertNull(NexaPortableThemeColor.parse("red"))
        assertNull(NexaPortableThemeColor.parse("#12345"))
        assertNull(NexaPortableThemeColor.parse("#gggggg"))

        // Host seam: static Text constants resolve through the set; dynamic
        // binding fallbacks are untouched, and the Empty set is the identity.
        val bindings = NexaPortableBindingState()
        assertEquals(
            "Hello",
            resolveText(NexaPortableText.Constant("hello"), bindings, contentCatalogs = baseline!!),
        )
        assertEquals(
            "hello",
            resolveText(NexaPortableText.Constant("hello"), bindings),
        )
        assertEquals(
            "absent",
            resolveText(NexaPortableText.Constant("absent"), bindings, contentCatalogs = baseline),
        )

        // Per-artifact isolation: candidate (fr) never leaks into baseline.
        val candidate = mixedSet(2, frBytes)
        assertEquals("Bonjour", candidate?.localizedText("hello", "hello"))
        assertEquals("Hello", baseline.localizedText("hello", "hello"))

        // Rejected candidate (bootstrap validation returns null) leaves the
        // baseline/LKG resolver resolving its own catalog.
        val badBytes = """{"format":1,"kind":"strings","locale":"en","entries":{"hello":}}""".encodeToByteArray()
        assertNull(
            validateNexaPortableContentCatalogs(
                digest(3),
                mapOf("resource-11" to descriptor(STRINGS_MEDIA, badBytes)),
                listOf(NexaPortableResource("resource-11", badBytes)),
            ),
        )
        assertEquals("Hello", baseline.localizedText("hello", "hello"))
    }

    @Test
    fun stringCatalogPreferenceIsExactThenLanguageThenFirstWins() {
        // Pure rank function: exact=0, language-prefix=1, fallback=2.
        assertEquals(0, nexaPortableLocalePreferenceRank("en-US", "en-us"))
        assertEquals(0, nexaPortableLocalePreferenceRank("en_US", "en-US"))
        assertEquals(1, nexaPortableLocalePreferenceRank("en", "en-US"))
        assertEquals(1, nexaPortableLocalePreferenceRank("en-GB", "en"))
        assertEquals(2, nexaPortableLocalePreferenceRank("fr", "en-US"))
        assertEquals(2, nexaPortableLocalePreferenceRank("en", ""))
        assertEquals(2, nexaPortableLocalePreferenceRank("", "en"))

        fun catalogBytes(locale: String, value: String) =
            """{"format":1,"kind":"strings","locale":"$locale","entries":{"hello":"$value"}}""".encodeToByteArray()
        val en = catalogBytes("en", "Hello")
        val fr = catalogBytes("fr", "Bonjour")
        val frCa = catalogBytes("fr-CA", "Allo")
        val descriptors = mapOf(
            "resource-11" to descriptor(STRINGS_MEDIA, en),
            "resource-12" to descriptor(STRINGS_MEDIA, fr),
            "resource-13" to descriptor(STRINGS_MEDIA, frCa),
        )
        val resources = listOf(
            NexaPortableResource("resource-11", en),
            NexaPortableResource("resource-12", fr),
            NexaPortableResource("resource-13", frCa),
        )
        fun resolved(hostLocale: String) =
            validateNexaPortableContentCatalogs(digest(9), descriptors, resources, hostLocale = hostLocale)
                ?.stringValue("hello")

        assertEquals("Allo", resolved("fr-CA")) // exact beats language-prefix
        assertEquals("Bonjour", resolved("fr-FR")) // language prefix, not sorted-first en
        assertEquals("Hello", resolved("en-US"))
        assertEquals("Hello", resolved("de-DE")) // fallback: first by sorted resource id
        assertEquals("Hello", resolved("")) // no host locale: historical first-wins
    }

    @Test
    fun decodesSection7DescriptorsWithContentCap() {
        fun section(entries: List<Triple<UInt, String, ByteArray>>): ByteBuffer {
            val total = 4 + entries.sumOf { 4 + 4 + it.second.encodeToByteArray().size + 8 + 32 }
            val buffer = ByteBuffer.allocate(total).order(ByteOrder.LITTLE_ENDIAN).apply {
                putInt(entries.size)
                entries.forEach { (id, media, bytes) ->
                    putInt(id.toInt())
                    val encoded = media.encodeToByteArray()
                    putInt(encoded.size)
                    put(encoded)
                    putLong(bytes.size.toLong())
                    put(sha(bytes))
                }
            }
            return ByteBuffer.wrap(buffer.array())
        }

        val decoded = decodeResourceDescriptors(
            section(
                listOf(
                    Triple(7u, "image/png", minimalPng),
                    Triple(8u, "image/jpeg", minimalJpeg),
                    Triple(9u, "image/webp", minimalWebp),
                    Triple(11u, STRINGS_MEDIA, "x".encodeToByteArray()),
                ),
            ),
        )
        assertEquals(setOf("resource-7", "resource-8", "resource-9", "resource-11"), decoded.keys)
        assertEquals("image/webp", decoded["resource-9"]?.mediaType)

        val oversizedCatalog = ByteArray(NEXA_PORTABLE_MAX_CONTENT_CATALOG_BYTES + 1)
        assertThrowsIllegal {
            decodeResourceDescriptors(section(listOf(Triple(11u, STRINGS_MEDIA, oversizedCatalog))))
        }
        assertThrowsIllegal {
            decodeResourceDescriptors(
                section(
                    listOf(
                        Triple(11u, STRINGS_MEDIA, "x".encodeToByteArray()),
                        Triple(11u, STRINGS_MEDIA, "y".encodeToByteArray()),
                    ),
                ),
            )
        }
    }

    private fun assertThrowsIllegal(block: () -> Unit) {
        try {
            block()
            error("expected IllegalArgumentException")
        } catch (_: IllegalArgumentException) {
            // expected
        }
    }

    private fun parse(identifier: String, media: String, json: String): NexaPortableContentCatalog {
        val result = NexaPortableContentCatalogParser.parse(identifier, media, json.encodeToByteArray())
        assertTrue(result is NexaPortableContentCatalogResult.Parsed)
        return (result as NexaPortableContentCatalogResult.Parsed).catalog
    }

    private fun installed(root: File, artifact: Int, resource: NexaPortableResource) =
        (NexaPortableResourceInstaller.install(root, digest(artifact), listOf(resource))
            as NexaPortableResourceInstallResult.Installed).resources

    private fun descriptor(media: String, bytes: ByteArray) =
        NexaPortableResourceDescriptor(media, bytes.size.toULong(), sha(bytes))

    private fun sha(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes)

    private fun digest(seed: Int) = ByteArray(32) { (seed + it).toByte() }

    private fun digestHex(seed: Int): String = digest(seed).joinToString("") {
        it.toUByte().toString(16).padStart(2, '0')
    }

    private fun frame(entries: List<Pair<String, ByteArray>>): ByteArray {
        val sorted = entries.sortedBy { it.first }
        val totalLength = 16 + sorted.sumOf { 44 + it.first.encodeToByteArray().size + it.second.size }
        return ByteBuffer.allocate(totalLength).order(ByteOrder.LITTLE_ENDIAN).apply {
            put("NXRS".encodeToByteArray())
            putShort(1)
            putShort(0)
            putInt(sorted.size)
            putInt(totalLength)
            sorted.forEach { (identifier, payload) ->
                val idBytes = identifier.encodeToByteArray()
                putShort(idBytes.size.toShort())
                putShort(0)
                putLong(payload.size.toLong())
                put(sha(payload))
                put(idBytes)
                put(payload)
            }
        }.array()
    }

    private companion object {
        const val STRINGS_MEDIA = "application/x-nexa-strings+json"
        const val THEME_MEDIA = "application/x-nexa-theme+json"
    }
}
