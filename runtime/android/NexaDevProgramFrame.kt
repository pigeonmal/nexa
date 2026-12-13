package __NEXA_PACKAGE__

import java.nio.ByteBuffer
import java.nio.charset.CodingErrorAction

internal enum class NexaDevResourceKind(val wireValue: String) {
    Translation("translation"),
    FontAsset("font_asset"),
}

internal data class NexaDevResourceId(
    val kind: NexaDevResourceKind,
    val namespace: String,
    val name: String,
)

internal sealed interface NexaDevResourceValue {
    data class Translation(val value: NexaDevValue) : NexaDevResourceValue
    data class FontAsset(val bytes: ByteArray) : NexaDevResourceValue
}

internal data class NexaDevResourceReplacement(
    val id: NexaDevResourceId,
    val value: NexaDevResourceValue,
)

__NEXA_DEV_IDENTITY_SCHEMA_KOTLIN__

__NEXA_DEV_DECLARATION_SCHEMA_KOTLIN__

internal data class NexaDevDeclarationId(val kind: NexaDevDeclarationKind, val name: String)

internal data class NexaDevDeclarationReplacement(
    val id: NexaDevDeclarationId,
    val declaration: NexaDevDeclaration,
)

__NEXA_DEV_DECLARATION_VALUES_KOTLIN__

internal data class NexaDevDeclarationOrdering(
    val kind: NexaDevDeclarationKind,
    val names: List<String>,
)

__NEXA_DEV_MODULE_UPDATE_SCHEMA_KOTLIN__
__NEXA_DEV_MODULE_UPDATE_VALUES_KOTLIN__

internal sealed interface NexaDevProgramFrame {
    class Snapshot(
        val revision: String,
        val module: NexaDevValue.ObjectValue,
        val identities: List<NexaDevStableIdentity>,
        val translations: Map<String, Map<String, NexaDevValue>>,
        val fontAssets: Map<String, ByteArray>,
    ) : NexaDevProgramFrame

    class Delta(
        val baseRevision: String,
        val revision: String,
        val replacements: List<NexaDevDeclarationReplacement>,
        val removals: List<NexaDevDeclarationId>,
        val orderings: List<NexaDevDeclarationOrdering>,
        val moduleUpdates: List<NexaDevModuleUpdate>,
        val resourceReplacements: List<NexaDevResourceReplacement>,
        val resourceRemovals: List<NexaDevResourceId>,
        val functionBodies: Map<String, NexaDevFunctionBody>,
        val identities: List<NexaDevStableIdentity>?,
    ) : NexaDevProgramFrame

    class IncompatibleFormat(val version: Int) : NexaDevProgramFrame

    companion object {
        /** Decode on the socket worker before handing the update to the store. */
        fun decode(bytes: ByteArray): NexaDevProgramFrame {
            val input = NexaDevMessagePackReader(ByteBuffer.wrap(bytes))
            val kind = input.byte()
            val payload = input.value(0).objectValue
                ?: error("Nexa development wire payload must be an object")
            require(input.isAtEnd) { "Unexpected trailing development program data" }
            val formatValue = payload[NexaDevKeys.PROTOCOL_VERSION]?.integerValue
                ?: error("Missing Dev IR protocol version")
            require(formatValue in 0..Int.MAX_VALUE.toLong()) { "Invalid Dev IR protocol version" }
            val format = formatValue.toInt()
            if (format != NexaDevSchema.DEV_IR_FORMAT_VERSION) return IncompatibleFormat(format)
            val revision = payload[NexaDevKeys.REVISION]?.stringValue
                ?: error("Missing Dev IR revision")
            require(revision.isNotEmpty())
            return when (kind) {
                __NEXA_WIRE_SNAPSHOT__ -> Snapshot(
                    revision,
                    payload[NexaDevKeys.MODULE] as? NexaDevValue.ObjectValue
                        ?: error("Missing Dev IR module"),
                    decodeIdentities(payload[NexaDevKeys.IDENTITIES]),
                    decodeTranslations(payload["translations"]),
                    decodeFontAssets(payload[NexaDevKeys.FONT_ASSETS]),
                )
                __NEXA_WIRE_DELTA__ -> {
                    val identities = payload[NexaDevKeys.IDENTITIES]?.let(::decodeIdentities)
                    val resourceReplacements = decodeResourceReplacements(
                        records(payload, NexaDevKeys.RESOURCE_REPLACEMENTS),
                    )
                    val resourceRemovals = decodeResourceIds(
                        records(payload, NexaDevKeys.RESOURCE_REMOVALS),
                    )
                    validateResourceDelta(resourceReplacements, resourceRemovals)
                    Delta(
                        payload[NexaDevKeys.BASE_REVISION]?.stringValue
                            ?: error("Missing Dev IR base revision"),
                        revision,
                        decodeDeclarationReplacements(records(payload, NexaDevKeys.REPLACEMENTS)),
                        decodeDeclarationIds(records(payload, NexaDevKeys.REMOVALS)),
                        decodeDeclarationOrderings(records(payload, NexaDevKeys.ORDERINGS)),
                        decodeModuleUpdates(records(payload, NexaDevKeys.MODULE_UPDATES)),
                        resourceReplacements,
                        resourceRemovals,
                        NexaDevFunctionBody.decode(payload),
                        identities,
                    )
                }
                else -> error("Invalid Nexa development program frame: $kind")
            }
        }

        private fun record(value: NexaDevValue, message: String): Map<String, NexaDevValue> =
            value.objectValue ?: error(message)

        private fun records(
            payload: Map<String, NexaDevValue>,
            key: String,
        ): List<NexaDevValue> = when (val value = payload[key]) {
            null -> emptyList()
            is NexaDevValue.ArrayValue -> value.values
            else -> error("Invalid record list: $key")
        }

        private fun decodeIdentities(raw: NexaDevValue?): List<NexaDevStableIdentity> {
            val values = raw?.arrayValue ?: error("Invalid stable identity section")
            val result = ArrayList<NexaDevStableIdentity>(values.size)
            val ids = HashSet<String>(values.size)
            for (value in values) {
                val identity = NexaDevStableIdentity.decode(value)
                    ?: error("Invalid stable identity record")
                require(ids.add(identity.id)) { "Duplicate stable identity" }
                result += identity
            }
            return result
        }

        private fun text(record: Map<String, NexaDevValue>, key: String, message: String): String =
            record[key]?.stringValue ?: error(message)

        private fun decodeDeclarationReplacements(records: List<NexaDevValue>): List<NexaDevDeclarationReplacement> =
            buildList(records.size) {
                val seen = HashSet<NexaDevDeclarationId>(records.size)
                for (rawRecord in records) {
                    val replacement = record(rawRecord, "Invalid declaration replacement")
                    require(replacement.size == 2)
                    val id = decodeDeclarationId(record(replacement["id"] ?: error("Missing declaration ID"), "Invalid declaration ID"))
                    val declaration = record(replacement["declaration"] ?: error("Missing declaration value"), "Invalid declaration value")
                    require(declaration.size == 2 && text(declaration, "kind", "Missing declaration kind") == id.kind.wireValue)
                    val value = declaration["value"] ?: error("Missing declaration payload")
                    require(value != NexaDevValue.Null && seen.add(id))
                    val typed = NexaDevDeclaration.decode(id.kind, value)
                    require(typed.kind == id.kind)
                    add(NexaDevDeclarationReplacement(id, typed))
                }
            }

        private fun decodeDeclarationIds(records: List<NexaDevValue>): List<NexaDevDeclarationId> =
            buildList(records.size) {
                val seen = HashSet<NexaDevDeclarationId>(records.size)
                for (rawRecord in records) {
                    val id = decodeDeclarationId(record(rawRecord, "Invalid declaration ID"))
                    require(id.kind != NexaDevDeclarationKind.AppBody && seen.add(id))
                    add(id)
                }
            }

        private fun decodeDeclarationId(record: Map<String, NexaDevValue>): NexaDevDeclarationId {
            val kindName = text(record, "kind", "Missing declaration kind")
            val kind = NexaDevDeclarationKind.values().firstOrNull { it.wireValue == kindName }
                ?: error("Unknown declaration kind")
            val name = text(record, "name", "Missing declaration name")
            require(name.isNotEmpty() && (kind != NexaDevDeclarationKind.AppBody || name == "app"))
            return NexaDevDeclarationId(kind, name)
        }

        private fun decodeDeclarationOrderings(records: List<NexaDevValue>): List<NexaDevDeclarationOrdering> =
            buildList(records.size) {
                val seen = HashSet<NexaDevDeclarationKind>(records.size)
                for (rawRecord in records) {
                    val ordering = record(rawRecord, "Invalid declaration ordering")
                    val kindName = text(ordering, "kind", "Missing declaration ordering kind")
                    val kind = NexaDevDeclarationKind.values().firstOrNull { it.wireValue == kindName }
                        ?: error("Unknown declaration ordering kind")
                    require(kind != NexaDevDeclarationKind.AppBody && seen.add(kind))
                    val names = ordering["names"]?.arrayValue ?: error("Missing declaration ordering names")
                    val orderedNames = ArrayList<String>(names.size)
                    val uniqueNames = HashSet<String>(names.size)
                    for (rawName in names) {
                        val name = rawName.stringValue ?: error("Invalid declaration ordering name")
                        require(name.isNotEmpty() && uniqueNames.add(name))
                        orderedNames += name
                    }
                    add(NexaDevDeclarationOrdering(kind, orderedNames))
                }
            }

        private fun decodeModuleUpdates(records: List<NexaDevValue>): List<NexaDevModuleUpdate> =
            buildList(records.size) {
                val seen = HashSet<NexaDevModuleUpdateKind>(records.size)
                for (rawRecord in records) {
                    val update = record(rawRecord, "Invalid module update")
                    val kindName = text(update, "kind", "Missing module update kind")
                    val kind = NexaDevModuleUpdateKind.values().firstOrNull { it.wireValue == kindName }
                        ?: error("Unknown module update kind")
                    require(update.size == 2 && "value" in update && seen.add(kind))
                    add(NexaDevModuleUpdate.decode(kind, update.getValue("value")))
                }
            }

        private fun decodeResourceReplacements(records: List<NexaDevValue>): List<NexaDevResourceReplacement> =
            buildList(records.size) {
                for (rawRecord in records) {
                    val replacement = record(rawRecord, "Invalid Nexa development resource replacement")
                    require(replacement.size == 2)
                    val id = decodeResourceId(record(replacement["id"] ?: error("Missing resource identity"), "Invalid resource identity"))
                    val value = record(replacement["value"] ?: error("Missing resource value"), "Invalid resource value")
                    require(value.size == 2 && text(value, "kind", "Missing resource kind") == id.kind.wireValue)
                    val payload = value["value"] ?: error("Missing resource payload")
                    val typed = when (id.kind) {
                        NexaDevResourceKind.Translation -> NexaDevResourceValue.Translation(payload)
                        NexaDevResourceKind.FontAsset -> {
                            val bytes = payload.arrayValue ?: error("Invalid font asset bytes")
                            NexaDevResourceValue.FontAsset(ByteArray(bytes.size) { byteIndex ->
                                val byte = bytes[byteIndex].integerValue ?: error("Invalid font asset byte")
                                require(byte in 0..255)
                                byte.toByte()
                            })
                        }
                    }
                    add(NexaDevResourceReplacement(id, typed))
                }
            }

        private fun decodeResourceIds(records: List<NexaDevValue>): List<NexaDevResourceId> =
            buildList(records.size) {
                for (rawRecord in records) {
                    add(decodeResourceId(record(rawRecord, "Invalid Nexa development resource identity")))
                }
            }

        private fun decodeResourceId(record: Map<String, NexaDevValue>): NexaDevResourceId {
            val kindName = text(record, "kind", "Missing resource kind")
            val kind = NexaDevResourceKind.values().firstOrNull { it.wireValue == kindName }
                ?: error("Invalid Nexa development resource kind")
            val namespace = text(record, "namespace", "Missing resource namespace")
            val name = text(record, "name", "Missing resource name")
            require(name.isNotEmpty())
            require((kind != NexaDevResourceKind.Translation || namespace.isNotEmpty()) &&
                (kind != NexaDevResourceKind.FontAsset || namespace.isEmpty()))
            return NexaDevResourceId(kind, namespace, name)
        }

        private fun decodeTranslations(raw: NexaDevValue?): Map<String, Map<String, NexaDevValue>> {
            val locales = raw?.objectValue ?: if (raw == null) emptyMap() else error("Invalid translation resources")
            return buildMap(locales.size) {
                for ((locale, value) in locales) {
                    require(locale.isNotEmpty()) { "Invalid translation locale" }
                    put(locale, value.objectValue ?: error("Invalid translation catalog"))
                }
            }
        }

        private fun decodeFontAssets(raw: NexaDevValue?): Map<String, ByteArray> {
            val assets = raw?.objectValue ?: if (raw == null) emptyMap() else error("Invalid font resources")
            return buildMap(assets.size) {
                for ((family, value) in assets) {
                    require(family.isNotEmpty()) { "Invalid font family" }
                    val bytes = value.arrayValue ?: error("Invalid font asset bytes")
                    put(family, ByteArray(bytes.size) { index ->
                        val byte = bytes[index].integerValue ?: error("Invalid font asset byte")
                        require(byte in 0..255)
                        byte.toByte()
                    })
                }
            }
        }

        private fun validateResourceDelta(
            replacements: List<NexaDevResourceReplacement>,
            removals: List<NexaDevResourceId>,
        ) {
            val ids = HashSet<NexaDevResourceId>(replacements.size + removals.size)
            for (id in removals) require(ids.add(id)) { "Duplicate resource update" }
            for (replacement in replacements) require(ids.add(replacement.id)) { "Conflicting resource update" }
        }

    }
}

internal class NexaDevFunctionBody(
    val expression: NexaDevExpressionRecord,
    val actions: List<NexaDevActionRecord>?,
) {
    companion object {
        fun decode(payload: Map<String, NexaDevValue>): Map<String, NexaDevFunctionBody> {
            val rawRecords = payload[NexaDevKeys.FUNCTION_BODIES] ?: return emptyMap()
            val records = rawRecords.objectValue ?: error("Invalid function body delta")
            return buildMap(records.size) {
                for ((name, recordValue) in records) {
                    val record = recordValue.objectValue ?: error("Invalid function body record")
                    val rawExpression = record["body"] ?: error("Missing function body expression")
                    val expression = NexaDevTaggedRecord.expression(rawExpression)
                    val rawActions = record["body_actions"] ?: NexaDevValue.Null
                    require(name.isNotEmpty())
                    val actions = when (val typed = rawActions) {
                        NexaDevValue.Null -> null
                        is NexaDevValue.ArrayValue -> typed.values.map { NexaDevTaggedRecord.action(it) }
                        else -> error("Invalid function body actions")
                    }
                    put(name, NexaDevFunctionBody(expression, actions))
                }
            }
        }
    }
}

private class NexaDevMessagePackReader(private val bytes: ByteBuffer) {
    private val utf8 = Charsets.UTF_8.newDecoder()
        .onMalformedInput(CodingErrorAction.REPORT)
        .onUnmappableCharacter(CodingErrorAction.REPORT)

    val isAtEnd: Boolean get() = !bytes.hasRemaining()

    fun byte(): Int = bytes.get().toInt() and 0xff

    private fun unsignedShort(): Int = bytes.short.toInt() and 0xffff

    fun value(depth: Int): NexaDevValue {
        require(depth < 256) { "Nexa development program nesting limit exceeded" }
        return when (val tag = byte()) {
            in 0x00..0x7f -> NexaDevValue.IntegerValue(tag.toLong())
            in 0x80..0x8f -> objectValue(tag and 0x0f, depth)
            in 0x90..0x9f -> array(tag and 0x0f, depth)
            in 0xa0..0xbf -> NexaDevValue.StringValue(string(tag and 0x1f))
            0xc0 -> NexaDevValue.Null
            0xc2 -> NexaDevValue.BooleanValue(false)
            0xc3 -> NexaDevValue.BooleanValue(true)
            0xca -> NexaDevValue.DecimalValue(bytes.float.toDouble())
            0xcb -> NexaDevValue.DecimalValue(bytes.double)
            0xcc -> NexaDevValue.IntegerValue(byte().toLong())
            0xcd -> NexaDevValue.IntegerValue(unsignedShort().toLong())
            0xce -> NexaDevValue.UnsignedValue(bytes.int.toUInt().toULong())
            0xcf -> NexaDevValue.UnsignedValue(bytes.long.toULong())
            0xd0 -> NexaDevValue.IntegerValue(bytes.get().toInt().toLong())
            0xd1 -> NexaDevValue.IntegerValue(bytes.short.toLong())
            0xd2 -> NexaDevValue.IntegerValue(bytes.int.toLong())
            0xd3 -> NexaDevValue.IntegerValue(bytes.long)
            0xd9 -> NexaDevValue.StringValue(string(byte()))
            0xda -> NexaDevValue.StringValue(string(unsignedShort()))
            0xdb -> NexaDevValue.StringValue(string(bytes.int))
            0xdc -> array(unsignedShort(), depth)
            0xdd -> array(bytes.int, depth)
            0xde -> objectValue(unsignedShort(), depth)
            0xdf -> objectValue(bytes.int, depth)
            in 0xe0..0xff -> NexaDevValue.IntegerValue((tag - 256).toLong())
            else -> error("Unsupported MessagePack value tag: $tag")
        }
    }

    private fun string(length: Int): String {
        require(length in 0..bytes.remaining()) { "Invalid MessagePack string length" }
        val end = bytes.position() + length
        val oldLimit = bytes.limit()
        bytes.limit(end)
        try {
            return utf8.decode(bytes).toString()
        } finally {
            bytes.limit(oldLimit)
        }
    }

    private fun array(count: Int, depth: Int): NexaDevValue.ArrayValue {
        require(count in 0..bytes.remaining()) { "Invalid MessagePack array length" }
        return NexaDevValue.ArrayValue(List(count) { value(depth + 1) })
    }

    private fun objectValue(count: Int, depth: Int): NexaDevValue.ObjectValue {
        require(count in 0..(bytes.remaining() / 2)) { "Invalid MessagePack object length" }
        val values = LinkedHashMap<String, NexaDevValue>(count)
        repeat(count) {
            val key = value(depth + 1).stringValue ?: error("MessagePack object key must be text")
            require(!values.containsKey(key)) { "Duplicate MessagePack object key" }
            values[key] = value(depth + 1)
        }
        return NexaDevValue.ObjectValue(values)
    }
}
