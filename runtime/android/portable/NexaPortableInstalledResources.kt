package dev.nexa.runtime.portable

import androidx.compose.runtime.staticCompositionLocalOf
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.security.MessageDigest
import java.util.UUID

/** Verified resource files selected together with one OTA artifact. */
internal class NexaPortableInstalledResources internal constructor(
    val artifactDigest: String,
    private val setDirectory: File,
    private val filesById: Map<String, File>,
) {
    val identifiers: Set<String> get() = filesById.keys

    /** Returns only a file indexed by the decoded signed resource frame. */
    fun file(identifier: String): File? {
        val file = filesById[identifier] ?: return null
        return try {
            val canonicalRoot = setDirectory.canonicalFile
            val canonicalFile = file.canonicalFile
            if (canonicalFile.parentFile == canonicalRoot && canonicalFile.isFile) canonicalFile else null
        } catch (_: IOException) {
            null
        }
    }

    fun open(identifier: String) = file(identifier)?.inputStream()

    companion object {
        val Empty = NexaPortableInstalledResources("", File("."), emptyMap())
    }
}

internal sealed interface NexaPortableResourceInstallResult {
    data class Installed(val resources: NexaPortableInstalledResources) : NexaPortableResourceInstallResult
    data object StorageFailure : NexaPortableResourceInstallResult
}

/**
 * Installs a decoded NXRS frame under an artifact-specific directory.
 * A candidate never changes a shared "current" pointer: the startup session
 * receives only its selected artifact's files, and fallback creates a session
 * with the previous slot's independently indexed directory.
 */
internal object NexaPortableResourceInstaller {
    private const val SETS_DIRECTORY = "sets"
    private const val COMPLETE_MARKER = ".nexa-resources-v1"

    fun install(
        root: File,
        artifactDigest: ByteArray,
        resources: List<NexaPortableResource>,
    ): NexaPortableResourceInstallResult {
        if (artifactDigest.size != 32 || resources.map { it.identifier }.toSet().size != resources.size) {
            return NexaPortableResourceInstallResult.StorageFailure
        }

        var staging: File? = null
        var backup: File? = null
        var preserveBackup = false
        return try {
            if ((!root.exists() && !root.mkdirs()) || !root.isDirectory) {
                return NexaPortableResourceInstallResult.StorageFailure
            }
            val canonicalRoot = root.canonicalFile
            val sets = File(canonicalRoot, SETS_DIRECTORY)
            if ((!sets.exists() && !sets.mkdir()) || !sets.isDirectory || sets.canonicalFile.parentFile != canonicalRoot) {
                return NexaPortableResourceInstallResult.StorageFailure
            }

            val artifactKey = artifactDigest.toHex()
            val target = File(sets, artifactKey)
            if (!target.exists()) {
                // Do not let an incomplete backup shadow a verified set.
                for (previous in sets.listFiles().orEmpty()) {
                    if (!previous.name.startsWith(".replaced-$artifactKey-")) continue
                    val complete = try {
                        isComplete(previous, artifactKey, resources)
                    } catch (_: IOException) {
                        false
                    }
                    if (complete && previous.renameTo(target)) break
                }
            }
            if (isComplete(target, artifactKey, resources)) {
                return NexaPortableResourceInstallResult.Installed(resourceSet(target, artifactKey, resources))
            }

            val candidate = File(sets, ".staging-${UUID.randomUUID()}")
            staging = candidate
            if (!candidate.mkdir()) return NexaPortableResourceInstallResult.StorageFailure
            val index = linkedMapOf<String, File>()
            for (resource in resources) {
                val fileName = sha256(resource.identifier.encodeToByteArray()).toHex()
                val file = File(candidate, fileName)
                FileOutputStream(file).use { output ->
                    output.write(resource.bytes)
                    output.fd.sync()
                }
                if (!matches(file, resource)) return NexaPortableResourceInstallResult.StorageFailure
                index[resource.identifier] = file
            }
            FileOutputStream(File(candidate, COMPLETE_MARKER)).use { output ->
                output.write(artifactKey.encodeToByteArray())
                output.fd.sync()
            }

            if (target.exists()) {
                val old = File(sets, ".replaced-${artifactKey}-${UUID.randomUUID()}")
                backup = old
                if (!target.renameTo(old)) return NexaPortableResourceInstallResult.StorageFailure
            }
            if (!candidate.renameTo(target)) {
                backup?.let { old ->
                    if (old.renameTo(target)) backup = null else preserveBackup = true
                }
                return NexaPortableResourceInstallResult.StorageFailure
            }
            staging = null
            backup?.deleteRecursively()
            backup = null
            NexaPortableResourceInstallResult.Installed(
                NexaPortableInstalledResources(
                    artifactDigest = artifactKey,
                    setDirectory = target,
                    filesById = index.mapValues { (_, stagedFile) -> File(target, stagedFile.name) },
                ),
            )
        } catch (_: Exception) {
            NexaPortableResourceInstallResult.StorageFailure
        } finally {
            staging?.deleteRecursively()
            if (!preserveBackup) {
                backup?.let { old ->
                    if (old.exists()) old.deleteRecursively()
                }
            }
        }
    }

    private fun resourceSet(
        directory: File,
        artifactKey: String,
        resources: List<NexaPortableResource>,
    ) = NexaPortableInstalledResources(
        artifactDigest = artifactKey,
        setDirectory = directory,
        filesById = resources.associate { resource ->
            resource.identifier to File(directory, sha256(resource.identifier.encodeToByteArray()).toHex())
        },
    )

    private fun isComplete(
        directory: File,
        artifactKey: String,
        resources: List<NexaPortableResource>,
    ): Boolean {
        if (!directory.isDirectory || directory.canonicalFile.parentFile != directory.parentFile?.canonicalFile) return false
        val marker = File(directory, COMPLETE_MARKER)
        if (marker.canonicalFile.parentFile != directory.canonicalFile ||
            !marker.isFile || marker.length() != artifactKey.length.toLong() ||
            marker.readText(Charsets.US_ASCII) != artifactKey
        ) return false
        return resources.all { resource ->
            matches(
                File(directory, sha256(resource.identifier.encodeToByteArray()).toHex()),
                resource,
            )
        }
    }

    private fun matches(file: File, resource: NexaPortableResource): Boolean {
        if (!file.isFile || file.canonicalFile.parentFile != file.parentFile?.canonicalFile ||
            file.length() != resource.bytes.size.toLong()
        ) return false
        val digest = MessageDigest.getInstance("SHA-256")
        FileInputStream(file).use { input ->
            val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
            while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                digest.update(buffer, 0, count)
            }
        }
        return MessageDigest.isEqual(digest.digest(), sha256(resource.bytes))
    }

    private fun sha256(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes)

    private fun ByteArray.toHex() = joinToString(separator = "") { byte ->
        byte.toUByte().toString(16).padStart(2, '0')
    }
}

internal val LocalNexaPortableResources = staticCompositionLocalOf {
    NexaPortableInstalledResources.Empty
}

/** One `.nxb` section-7 resource descriptor, keyed in decoders as `resource-<id>`. */
internal data class NexaPortableResourceDescriptor(
    val mediaType: String,
    val byteLength: ULong,
    val sha256: ByteArray,
)

/**
 * Bounded JSON content-catalog media types. Mirrors nexa-program's
 * `STRING_CATALOG_MEDIA_TYPE` / `THEME_CATALOG_MEDIA_TYPE` and caps exactly:
 * strings `{"format":1,"kind":"strings","locale":..,"entries":{..}}`,
 * theme `{"format":1,"kind":"theme","name":..,"tokens":{..}}`.
 */
internal enum class NexaPortableContentKind(
    val mediaType: String,
    val jsonKind: String,
    val qualifierKey: String,
    val entriesKey: String,
) {
    STRINGS("application/x-nexa-strings+json", "strings", "locale", "entries"),
    THEME("application/x-nexa-theme+json", "theme", "name", "tokens");

    companion object {
        fun forMediaType(mediaType: String): NexaPortableContentKind? =
            entries.firstOrNull { it.mediaType == mediaType }
    }
}

internal const val NEXA_PORTABLE_MAX_CONTENT_CATALOG_BYTES = 1_048_576
internal const val NEXA_PORTABLE_MAX_CONTENT_CATALOG_ENTRIES = 8_192
internal const val NEXA_PORTABLE_MAX_CONTENT_CATALOG_KEY_BYTES = 256
internal const val NEXA_PORTABLE_MAX_CONTENT_CATALOG_VALUE_BYTES = 4_096

/** One parsed, validated content catalog scoped to a single artifact. */
internal data class NexaPortableContentCatalog(
    val resourceIdentifier: String,
    val kind: NexaPortableContentKind,
    val qualifier: String,
    val entries: Map<String, String>,
) {
    operator fun get(key: String): String? = entries[key]
}

/** Normalizes a locale tag for preference matching (case/underscore-insensitive). */
internal fun normalizeNexaPortableLocale(locale: String): String =
    locale.trim().replace('_', '-').lowercase()

/**
 * Deterministic multi-catalog preference rank: 0 = exact locale match,
 * 1 = language-prefix match (same language subtag, e.g. catalog `en` for
 * host `en-US`), 2 = fallback. Pure function of the two tags.
 */
internal fun nexaPortableLocalePreferenceRank(catalogLocale: String, preferredLocale: String): Int {
    val catalog = normalizeNexaPortableLocale(catalogLocale)
    val preferred = normalizeNexaPortableLocale(preferredLocale)
    if (catalog.isEmpty() || preferred.isEmpty()) return 2
    if (catalog == preferred) return 0
    val catalogLanguage = catalog.substringBefore('-')
    val preferredLanguage = preferred.substringBefore('-')
    return if (catalogLanguage.isNotEmpty() && catalogLanguage == preferredLanguage) 1 else 2
}

/**
 * String catalogs in resolution order: exact locale match first, then
 * language-prefix matches, then first-wins fallback; resource id breaks
 * ties inside each rank so resolution stays deterministic.
 */
internal fun nexaPortableOrderedStringCatalogs(
    catalogs: Collection<NexaPortableContentCatalog>,
    preferredLocale: String,
): List<NexaPortableContentCatalog> =
    catalogs
        .filter { it.kind == NexaPortableContentKind.STRINGS }
        .sortedWith(
            compareBy<NexaPortableContentCatalog> { catalog ->
                nexaPortableLocalePreferenceRank(catalog.qualifier, preferredLocale)
            }.thenBy { it.resourceIdentifier },
        )

/** Immutable catalog set for exactly one selected artifact. */
internal class NexaPortableContentCatalogSet internal constructor(
    val artifactDigest: String,
    private val catalogsById: Map<String, NexaPortableContentCatalog>,
    /** Session host locale (BCP-47-ish tag); empty means plain first-wins. */
    val preferredLocale: String = "",
) {
    val identifiers: Set<String> get() = catalogsById.keys

    fun catalog(resourceIdentifier: String): NexaPortableContentCatalog? =
        catalogsById[resourceIdentifier]

    fun value(resourceIdentifier: String, key: String): String? =
        catalogsById[resourceIdentifier]?.entries?.get(key)

    /** Kind-scoped lookups across this artifact's catalogs only:
     *  exact-locale, then language-prefix, then sorted resource-id
     *  first-wins fallback for deterministic resolution. */
    fun stringValue(key: String): String? {
        for (catalog in nexaPortableOrderedStringCatalogs(catalogsById.values, preferredLocale)) {
            catalog.entries[key]?.let { return it }
        }
        return null
    }

    /** `catalog[key] ?? fallback` — the fallback is the compiled constant. */
    fun localizedText(key: String, fallback: String): String =
        stringValue(key) ?: fallback

    fun themeValue(token: String): String? {
        for (identifier in identifiers.sorted()) {
            val catalog = catalogsById[identifier] ?: continue
            if (catalog.kind != NexaPortableContentKind.THEME) continue
            catalog.entries[token]?.let { return it }
        }
        return null
    }

    fun themeToken(token: String, fallback: String): String =
        themeValue(token) ?: fallback

    fun themeColor(token: String): NexaPortableThemeColor? =
        themeValue(token)?.let(NexaPortableThemeColor::parse)

    companion object {
        val Empty = NexaPortableContentCatalogSet("", emptyMap())
    }
}

/** One `#rrggbb` / `#rrggbbaa` theme color token value (0..255 components). */
internal data class NexaPortableThemeColor(
    val red: Int,
    val green: Int,
    val blue: Int,
    val alpha: Int = 0xff,
) {
    /** Packed ARGB for Compose `Color(argb)`. */
    val argb: Int get() = (alpha shl 24) or (red shl 16) or (green shl 8) or blue

    companion object {
        fun parse(value: String): NexaPortableThemeColor? {
            if (!value.startsWith("#") || (value.length != 7 && value.length != 9)) return null
            fun component(start: Int): Int? =
                value.substring(start, start + 2).toIntOrNull(16)
            val red = component(1) ?: return null
            val green = component(3) ?: return null
            val blue = component(5) ?: return null
            val alpha = if (value.length == 9) component(7) ?: return null else 0xff
            return NexaPortableThemeColor(red, green, blue, alpha)
        }
    }
}

/**
 * Artifact-scoped string/theme catalogs for the selected startup artifact.
 * `null` equivalent is [NexaPortableContentCatalogSet.Empty], which resolves
 * every lookup to its compiled fallback.
 */
internal val LocalNexaPortableContentCatalogs = staticCompositionLocalOf {
    NexaPortableContentCatalogSet.Empty
}

internal enum class NexaPortableContentCatalogError {
    EMPTY,
    OVERSIZED,
    INVALID_UTF8,
    MALFORMED_JSON,
    DUPLICATE_KEY,
    UNKNOWN_OR_MISSING_FIELD,
    WRONG_KIND,
    DUPLICATE_RESOURCE,
    EMPTY_ENTRIES,
    ENTRY_LIMIT,
    KEY_LIMIT,
    VALUE_LIMIT,
    UNSUPPORTED_MEDIA_TYPE,
}

internal sealed interface NexaPortableContentCatalogResult {
    data class Parsed(val catalog: NexaPortableContentCatalog) : NexaPortableContentCatalogResult
    data class Rejected(val error: NexaPortableContentCatalogError) : NexaPortableContentCatalogResult
}

/**
 * Strict bounded parser for the two catalog shapes. Platform JSON parsers
 * silently keep the last duplicate key, so this small parser rejects
 * duplicate keys at every object level, unknown top-level fields, trailing
 * data, unescaped controls, and lone surrogates. Run off the UI path (the
 * bootstrap calls it on IO inside the startup transaction).
 */
internal object NexaPortableContentCatalogParser {
    fun parse(
        resourceIdentifier: String,
        mediaType: String,
        bytes: ByteArray,
    ): NexaPortableContentCatalogResult {
        val kind = NexaPortableContentKind.forMediaType(mediaType)
            ?: return rejected(NexaPortableContentCatalogError.UNSUPPORTED_MEDIA_TYPE)
        if (bytes.isEmpty()) return rejected(NexaPortableContentCatalogError.EMPTY)
        if (bytes.size > NEXA_PORTABLE_MAX_CONTENT_CATALOG_BYTES) {
            return rejected(NexaPortableContentCatalogError.OVERSIZED)
        }
        val text = try {
            Charsets.UTF_8.newDecoder()
                .onMalformedInput(java.nio.charset.CodingErrorAction.REPORT)
                .onUnmappableCharacter(java.nio.charset.CodingErrorAction.REPORT)
                .decode(java.nio.ByteBuffer.wrap(bytes)).toString()
        } catch (_: Exception) {
            return rejected(NexaPortableContentCatalogError.INVALID_UTF8)
        }
        return try {
            val parsed = Cursor(text).parseCatalog(kind)
            NexaPortableContentCatalogResult.Parsed(
                NexaPortableContentCatalog(resourceIdentifier, kind, parsed.first, parsed.second),
            )
        } catch (failure: CatalogFailure) {
            rejected(failure.error)
        }
    }

    private fun rejected(error: NexaPortableContentCatalogError) =
        NexaPortableContentCatalogResult.Rejected(error)

    private class CatalogFailure(val error: NexaPortableContentCatalogError) : Exception()

    private class Cursor(private val text: String) {
        private var index = 0

        /** Returns (qualifier, entries). */
        fun parseCatalog(kind: NexaPortableContentKind): Pair<String, Map<String, String>> {
            var format: String? = null
            var jsonKind: String? = null
            var locale: String? = null
            var themeName: String? = null
            var entries: Map<String, String>? = null
            var tokens: Map<String, String>? = null
            val seenTopKeys = HashSet<String>()
            skipWhitespace()
            expect('{')
            skipWhitespace()
            if (peek() == '}') fail(NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD)
            while (true) {
                skipWhitespace()
                val key = parseString()
                if (!seenTopKeys.add(key)) fail(NexaPortableContentCatalogError.DUPLICATE_KEY)
                skipWhitespace()
                expect(':')
                skipWhitespace()
                when (key) {
                    "format" -> format = parseNumberToken()
                    "kind" -> jsonKind = parseString()
                    // Both qualifier/entries spellings parse here; the kind
                    // check below decides which pair this catalog must use,
                    // so a theme catalog under a strings media type reports
                    // WRONG_KIND instead of an unknown-field error.
                    "locale" -> locale = parseString()
                    "name" -> themeName = parseString()
                    "entries" -> entries = parseEntries()
                    "tokens" -> tokens = parseEntries()
                    else -> fail(NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD)
                }
                skipWhitespace()
                when (next()) {
                    ',' -> continue
                    '}' -> break
                    else -> fail(NexaPortableContentCatalogError.MALFORMED_JSON)
                }
            }
            skipWhitespace()
            if (index != text.length) fail(NexaPortableContentCatalogError.MALFORMED_JSON)
            if (format != "1") fail(NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD)
            if (jsonKind == null) fail(NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD)
            if (jsonKind != kind.jsonKind) fail(NexaPortableContentCatalogError.WRONG_KIND)
            val qualifier: String?
            val selectedEntries: Map<String, String>?
            if (kind == NexaPortableContentKind.STRINGS) {
                if (themeName != null || tokens != null) fail(NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD)
                qualifier = locale
                selectedEntries = entries
            } else {
                if (locale != null || entries != null) fail(NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD)
                qualifier = themeName
                selectedEntries = tokens
            }
            val validQualifier = qualifier
            if (validQualifier.isNullOrEmpty() ||
                validQualifier.toByteArray(Charsets.UTF_8).size > 64 ||
                validQualifier.any { it.code < 0x20 }
            ) {
                fail(NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD)
            }
            val validEntries = selectedEntries
                ?: fail(NexaPortableContentCatalogError.UNKNOWN_OR_MISSING_FIELD)
            if (validEntries.isEmpty()) fail(NexaPortableContentCatalogError.EMPTY_ENTRIES)
            return validQualifier to validEntries
        }

        private fun parseEntries(): Map<String, String> {
            val entries = linkedMapOf<String, String>()
            expect('{')
            skipWhitespace()
            if (peek() == '}') {
                index++
                return entries
            }
            while (true) {
                skipWhitespace()
                val key = parseString()
                if (key.isEmpty() || key.any { it.code < 0x20 }) {
                    fail(NexaPortableContentCatalogError.KEY_LIMIT)
                }
                if (key.toByteArray(Charsets.UTF_8).size > NEXA_PORTABLE_MAX_CONTENT_CATALOG_KEY_BYTES) {
                    fail(NexaPortableContentCatalogError.KEY_LIMIT)
                }
                if (entries.containsKey(key)) fail(NexaPortableContentCatalogError.DUPLICATE_KEY)
                if (entries.size >= NEXA_PORTABLE_MAX_CONTENT_CATALOG_ENTRIES) {
                    fail(NexaPortableContentCatalogError.ENTRY_LIMIT)
                }
                skipWhitespace()
                expect(':')
                skipWhitespace()
                val value = parseString()
                if (value.toByteArray(Charsets.UTF_8).size > NEXA_PORTABLE_MAX_CONTENT_CATALOG_VALUE_BYTES) {
                    fail(NexaPortableContentCatalogError.VALUE_LIMIT)
                }
                entries[key] = value
                skipWhitespace()
                when (next()) {
                    ',' -> continue
                    '}' -> return entries
                    else -> fail(NexaPortableContentCatalogError.MALFORMED_JSON)
                }
            }
        }

        private fun parseNumberToken(): String {
            val start = index
            while (index < text.length) {
                val c = text[index]
                if (c.isDigit() || c == '-' || c == '+' || c == '.' || c == 'e' || c == 'E') index++ else break
            }
            if (index == start) fail(NexaPortableContentCatalogError.MALFORMED_JSON)
            return text.substring(start, index)
        }

        private fun parseString(): String {
            expect('"')
            val out = StringBuilder()
            while (true) {
                if (index >= text.length) fail(NexaPortableContentCatalogError.MALFORMED_JSON)
                val c = text[index++]
                when {
                    c == '"' -> return out.toString()
                    c == '\\' -> out.append(parseEscape())
                    c.code < 0x20 -> fail(NexaPortableContentCatalogError.MALFORMED_JSON)
                    else -> out.append(c)
                }
            }
        }

        private fun parseEscape(): CharSequence {
            if (index >= text.length) fail(NexaPortableContentCatalogError.MALFORMED_JSON)
            return when (val e = text[index++]) {
                '"', '\\', '/' -> e.toString()
                'b' -> "\b"
                'f' -> ""
                'n' -> "\n"
                'r' -> "\r"
                't' -> "\t"
                'u' -> {
                    val first = parseHex4()
                    when {
                        first in 0xD800..0xDBFF -> {
                            if (index + 1 >= text.length || text[index] != '\\' || text[index + 1] != 'u') {
                                fail(NexaPortableContentCatalogError.MALFORMED_JSON)
                            }
                            index += 2
                            val second = parseHex4()
                            if (second !in 0xDC00..0xDFFF) {
                                fail(NexaPortableContentCatalogError.MALFORMED_JSON)
                            }
                            String(Character.toChars(0x10000 + ((first - 0xD800) shl 10) + (second - 0xDC00)))
                        }
                        first in 0xDC00..0xDFFF -> fail(NexaPortableContentCatalogError.MALFORMED_JSON)
                        else -> first.toChar().toString()
                    }
                }
                else -> fail(NexaPortableContentCatalogError.MALFORMED_JSON)
            }
        }

        private fun parseHex4(): Int {
            if (index + 4 > text.length) fail(NexaPortableContentCatalogError.MALFORMED_JSON)
            var value = 0
            repeat(4) {
                val digit = Character.digit(text[index++], 16)
                if (digit < 0) fail(NexaPortableContentCatalogError.MALFORMED_JSON)
                value = value * 16 + digit
            }
            return value
        }

        private fun skipWhitespace() {
            while (index < text.length && text[index] in " \t\n\r") index++
        }

        private fun peek(): Char =
            if (index < text.length) text[index] else fail(NexaPortableContentCatalogError.MALFORMED_JSON)

        private fun next(): Char =
            if (index < text.length) text[index++] else fail(NexaPortableContentCatalogError.MALFORMED_JSON)

        private fun expect(expected: Char) {
            if (next() != expected) fail(NexaPortableContentCatalogError.MALFORMED_JSON)
        }

        private fun fail(error: NexaPortableContentCatalogError): Nothing =
            throw CatalogFailure(error)
    }
}

/**
 * Validates every content-catalog descriptor against its NXRS frame bytes
 * (exact length + SHA-256) and parses each catalog. Returns null on any
 * mismatch so the caller rejects the whole candidate before activation.
 * Non-catalog descriptors are ignored here; the bootstrap checks them
 * against the frame separately.
 */
internal fun validateNexaPortableContentCatalogs(
    artifactDigest: ByteArray,
    descriptors: Map<String, NexaPortableResourceDescriptor>,
    resources: List<NexaPortableResource>,
    hostLocale: String = "",
): NexaPortableContentCatalogSet? {
    val byId = resources.associateBy { it.identifier }
    if (byId.size != resources.size) return null
    val catalogs = linkedMapOf<String, NexaPortableContentCatalog>()
    for ((identifier, descriptor) in descriptors) {
        NexaPortableContentKind.forMediaType(descriptor.mediaType) ?: continue
        val resource = byId[identifier] ?: return null
        if (resource.bytes.size.toULong() != descriptor.byteLength) return null
        val digest = MessageDigest.getInstance("SHA-256").digest(resource.bytes)
        if (!MessageDigest.isEqual(digest, descriptor.sha256)) return null
        when (val parsed = NexaPortableContentCatalogParser.parse(identifier, descriptor.mediaType, resource.bytes)) {
            is NexaPortableContentCatalogResult.Parsed -> {
                if (catalogs.put(identifier, parsed.catalog) != null) return null
            }
            is NexaPortableContentCatalogResult.Rejected -> return null
        }
    }
    return NexaPortableContentCatalogSet(
        artifactDigest = artifactDigest.toCatalogHex(),
        catalogsById = catalogs,
        preferredLocale = hostLocale,
    )
}

private fun ByteArray.toCatalogHex() = joinToString(separator = "") { byte ->
    byte.toUByte().toString(16).padStart(2, '0')
}
