package dev.nexa.runtime.portable

import android.net.Uri
import android.util.Log
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.snapshots.Snapshot
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.net.InetSocketAddress
import java.net.Socket
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

private const val PORTABLE_UPDATE_FORMAT = "program_delta_v1"
private const val PORTABLE_MAX_WEBSOCKET_MESSAGE_BYTES = 32 * 1024 * 1024
private const val PORTABLE_CONNECT_TIMEOUT_MS = 5_000

private data class NexaPortableMountSchedule(val revision: ULong)

internal data class NexaPortableWelcome(
    val protocolVersion: Int,
    val devIrFormatVersion: Int,
    val updateFormat: String,
)

/**
 * WebSocket connection for the opt-in portable Android host. It intentionally
 * does not share the legacy Dev IR client or its JSON patch decoder.
 *
 * Call [confirmMountedCandidate] only after the candidate's Compose content has
 * drawn. The [NexaPortableDevHost] adapter below supplies that draw fence.
 */
internal class NexaPortableDevConnection(
    private val receiver: NexaPortableDevReceiver,
    private val protocolVersion: Int,
    private val devIrFormatVersion: Int,
    private val outboundTextForTesting: ((String) -> Unit)? = null,
) {
    private val active = AtomicBoolean(false)
    private val started = AtomicBoolean(false)
    private val fallbackState = mutableStateOf<String?>(null)
    private val frameIds = AtomicLong(1L)
    private val connectionLock = Any()
    private val writer = Executors.newSingleThreadExecutor { task ->
        Thread(task, "nexa-portable-dev-writer").apply { isDaemon = true }
    }
    @Volatile private var socket: Socket? = null
    @Volatile private var output: BufferedOutputStream? = null
    @Volatile private var frameFenceEnabled = false
    private var worker: Thread? = null
    private val mountGate = AtomicReference<CompletableDeferred<Unit>?>(null)

    /**
     * Non-null when the server did not negotiate `program_delta_v1` (or asked
     * for a rebuild before a portable program mounted). The host renders the
     * Dev IR runtime and this diagnostic instead of a silent downgrade.
     */
    val fallbackReason: String? get() = fallbackState.value

    /** Starts a separate portable protocol session on a background thread. */
    fun connect(serverUrl: String, sessionToken: String) {
        synchronized(connectionLock) {
            check(started.compareAndSet(false, true)) { "portable dev connection already started" }
            active.set(true)
            worker = Thread({ runConnection(serverUrl, sessionToken) }, "nexa-portable-dev-websocket")
                .apply { isDaemon = true; start() }
        }
    }

    fun disconnect() {
        active.set(false)
        releaseMountWaiter()
        val connection = synchronized(connectionLock) {
            val current = socket
            socket = null
            current to worker
        }
        runCatching { connection.first?.close() }
        connection.second?.interrupt()
        writer.shutdownNow()
    }

    /**
     * Commits and acknowledges the currently mounted candidate. A stale draw
     * callback cannot confirm a newer candidate or send an acknowledgement.
     */
    suspend fun confirmMountedCandidate(revision: ULong): Boolean {
        if (receiver.pendingRevision != revision) return false
        val kind = receiver.pendingCandidateKind ?: return false
        val result = when (kind) {
            NexaPortableCandidateKind.BASELINE -> receiver.confirmPendingBaseline()
            NexaPortableCandidateKind.LIVE_DELTA -> receiver.confirmPendingLiveDelta()
        }
        if (result !is NexaPortableReceiverResult.CandidateConfirmed || result.revision != revision) {
            return false
        }
        sendText(acknowledgeMessage(revision.toString()))
        if (frameFenceEnabled) {
            sendText(framePresentedMessage(revision.toString(), frameIds.getAndIncrement()))
        }
        mountGate.get()?.complete(Unit)
        return true
    }

    /** Receives one binary transport frame; exposed for focused fixture tests. */
    internal suspend fun receiveProgramFrame(encodedFrame: ByteArray): NexaPortableReceiverResult {
        val result = receiver.receive(encodedFrame)
        if (result is NexaPortableReceiverResult.Rejected) {
            if (receiver.session == null &&
                result.reason == NexaPortableReceiverRejection.BASELINE_REJECTED
            ) {
                // No portable program ever mounted: this program is outside
                // the portable subset. Stop and let the host show Dev IR with
                // the reason instead of retrying the same baseline forever.
                publishFallback(
                    "The portable runtime rejected this program (${result.runtimeFailure ?: "invalid program"}); using the Dev IR runtime.",
                )
            } else {
                sendText(requestFullModuleMessage())
            }
        }
        return result
    }

    private fun runConnection(serverUrl: String, sessionToken: String) {
        var retryDelayMs = 50L
        while (active.get()) {
            try {
                connectOnce(serverUrl, sessionToken)
                retryDelayMs = 50L
            } catch (error: PortableHandshakeException) {
                Log.e(TAG, error.message ?: "portable dev handshake failed", error)
                active.set(false)
            } catch (error: Exception) {
                if (active.get()) Log.w(TAG, "portable dev connection ended; reconnecting", error)
            } finally {
                releaseMountWaiter()
                val oldOutput = output
                output = null
                runCatching { oldOutput?.close() }
                val oldSocket = synchronized(connectionLock) {
                    val current = socket
                    socket = null
                    current
                }
                runCatching { oldSocket?.close() }
                if (active.get()) {
                    runCatching {
                        runBlocking { receiver.rollbackPendingCandidate() }
                    }.onFailure { Log.w(TAG, "could not discard an unmounted portable candidate", it) }
                }
            }
            if (active.get()) {
                try {
                    Thread.sleep(retryDelayMs)
                    retryDelayMs = (retryDelayMs * 2).coerceAtMost(1_000L)
                } catch (_: InterruptedException) {
                    Thread.currentThread().interrupt()
                    active.set(false)
                }
            }
        }
    }

    private fun connectOnce(serverUrl: String, sessionToken: String) {
        frameFenceEnabled = false
        val uri = Uri.parse(serverUrl)
        val host = uri.host ?: throw IllegalArgumentException("portable dev URL has no host")
        require(uri.scheme == "ws" || uri.scheme == "http") {
            "portable dev connection requires a ws:// URL"
        }
        val port = uri.port.takeIf { it > 0 } ?: 80
        val connection = Socket()
        synchronized(connectionLock) {
            if (!active.get()) {
                connection.close()
                return
            }
            socket = connection
        }
        connection.connect(InetSocketAddress(host, port), PORTABLE_CONNECT_TIMEOUT_MS)
        connection.tcpNoDelay = true
        val input = BufferedInputStream(connection.getInputStream())
        val stream = BufferedOutputStream(connection.getOutputStream())
        output = stream
        websocketUpgrade(uri, host, port, input, stream)
        sendText(helloMessage(sessionToken, protocolVersion, devIrFormatVersion))

        var welcomed = false
        while (active.get()) {
            val message = readWebSocketMessage(input, stream) ?: return
            when (message.opcode) {
                OPCODE_TEXT -> {
                    val accepted = handleControlMessage(message.payload.toString(Charsets.UTF_8))
                    if (accepted) welcomed = true
                }
                OPCODE_BINARY -> {
                    if (!welcomed) throw PortableHandshakeException("portable program arrived before Welcome")
                    val gate = CompletableDeferred<Unit>()
                    mountGate.set(gate)
                    try {
                        val result = runBlocking { receiveProgramFrame(message.payload) }
                        val candidateRevision = when (result) {
                            is NexaPortableReceiverResult.BaselinePending -> result.revision
                            is NexaPortableReceiverResult.LiveDeltaPending -> result.candidateRevision
                            else -> null
                        }
                        if (candidateRevision != null && receiver.pendingRevision == candidateRevision) {
                            runBlocking { gate.await() }
                        } else {
                            gate.complete(Unit)
                        }
                    } finally {
                        mountGate.compareAndSet(gate, null)
                    }
                }
                else -> Unit
            }
        }
    }

    /** Returns true only for the validated Welcome message. */
    private fun handleControlMessage(text: String): Boolean {
        val envelope = JSONObject(text)
        val type = envelope.optString("type")
        val payload = envelope.optJSONObject("payload") ?: JSONObject()
        when (type) {
            "welcome" -> {
                val welcome = NexaPortableWelcome(
                    protocolVersion = payload.optInt("protocol_version", -1),
                    devIrFormatVersion = payload.optInt("dev_ir_format_version", -1),
                    updateFormat = payload.optString("update_format"),
                )
                fallbackReasonFor(welcome, protocolVersion, devIrFormatVersion)?.let { reason ->
                    publishFallback(reason)
                    return false
                }
                try {
                    validateWelcome(welcome, protocolVersion, devIrFormatVersion)
                } catch (error: IllegalStateException) {
                    throw PortableHandshakeException(error.message ?: "portable Welcome was rejected")
                }
                return true
            }
            "frame_fence" -> frameFenceEnabled = payload.optBoolean("enabled", false)
            "rebuild_required" -> publishFallback(
                payload.optString("reason", "portable dev host rebuild required"),
            )
            "restart" -> Log.w(TAG, payload.optString("reason", "portable dev host requested a restart"))
        }
        return false
    }

    /**
     * Publishes the explicit fallback diagnostic and stops the portable
     * reconnect loop so the host can select the Dev IR runtime.
     */
    private fun publishFallback(reason: String) {
        Snapshot.withMutableSnapshot { fallbackState.value = reason }
        active.set(false)
    }

    private fun sendText(text: String) {
        outboundTextForTesting?.let {
            it(text)
            return
        }
        if (!active.get()) return
        val stream = output ?: return
        runCatching {
            writer.execute {
                if (!active.get()) return@execute
                runCatching { writeWebSocketFrame(stream, OPCODE_TEXT, text.toByteArray(Charsets.UTF_8)) }
                    .onFailure { Log.w(TAG, "could not send portable dev control message", it) }
            }
        }.onFailure { Log.w(TAG, "portable dev writer is no longer available", it) }
    }

    private fun releaseMountWaiter() {
        mountGate.getAndSet(null)?.complete(Unit)
    }

    private fun websocketUpgrade(
        uri: Uri,
        host: String,
        port: Int,
        input: BufferedInputStream,
        output: BufferedOutputStream,
    ) {
        val keyBytes = ByteArray(16).also(SecureRandom()::nextBytes)
        val key = android.util.Base64.encodeToString(keyBytes, android.util.Base64.NO_WRAP)
        val path = uri.encodedPath?.takeIf { it.isNotEmpty() } ?: "/"
        val target = path + (uri.encodedQuery?.let { "?$it" } ?: "")
        val hostHeader = if (host.contains(':')) "[$host]" else host
        output.write(
            ("GET $target HTTP/1.1\r\n" +
                "Host: $hostHeader:$port\r\n" +
                "Upgrade: websocket\r\n" +
                "Connection: Upgrade\r\n" +
                "Sec-WebSocket-Key: $key\r\n" +
                "Sec-WebSocket-Version: 13\r\n\r\n").toByteArray(Charsets.ISO_8859_1),
        )
        output.flush()
        val headers = readHttpHeaders(input).split("\r\n")
        val expectedAccept = android.util.Base64.encodeToString(
            MessageDigest.getInstance("SHA-1").digest(
                (key + WEBSOCKET_GUID).toByteArray(Charsets.ISO_8859_1),
            ),
            android.util.Base64.NO_WRAP,
        )
        val accept = headers.drop(1).firstOrNull {
            it.substringBefore(':').equals("Sec-WebSocket-Accept", ignoreCase = true)
        }?.substringAfter(':')?.trim()
        require(headers.firstOrNull()?.startsWith("HTTP/1.1 101") == true && accept == expectedAccept) {
            "Nexa portable dev server rejected WebSocket upgrade"
        }
    }

    private fun readHttpHeaders(input: BufferedInputStream): String {
        val output = ByteArrayOutputStream()
        while (output.size() < 16_384) {
            val next = input.read()
            if (next < 0) throw EOFException("WebSocket upgrade response ended early")
            output.write(next)
            val bytes = output.toByteArray()
            val length = bytes.size
            if (length >= 4 && bytes[length - 4] == 13.toByte() && bytes[length - 3] == 10.toByte() &&
                bytes[length - 2] == 13.toByte() && bytes[length - 1] == 10.toByte()
            ) return bytes.toString(Charsets.ISO_8859_1)
        }
        throw IllegalArgumentException("WebSocket upgrade headers exceed 16 KiB")
    }

    private fun readWebSocketMessage(
        input: BufferedInputStream,
        output: BufferedOutputStream,
    ): WebSocketMessage? {
        var messageOpcode = -1
        val message = ByteArrayOutputStream()
        while (true) {
            val first = input.read()
            if (first < 0) return null
            val second = input.read()
            if (second < 0) throw EOFException("WebSocket frame ended early")
            val fin = first and 0x80 != 0
            require(first and 0x70 == 0) { "unsupported WebSocket extension bits" }
            val opcode = first and 0x0f
            var length = (second and 0x7f).toLong()
            when (length) {
                126L -> length = (readByte(input).toLong() shl 8) or readByte(input).toLong()
                127L -> {
                    length = 0L
                    repeat(8) { length = (length shl 8) or readByte(input).toLong() }
                }
            }
            require(length in 0..PORTABLE_MAX_WEBSOCKET_MESSAGE_BYTES.toLong()) {
                "portable WebSocket message exceeds 32 MiB"
            }
            val masked = second and 0x80 != 0
            val mask = if (masked) ByteArray(4).also { readFully(input, it) } else null
            val payload = ByteArray(length.toInt())
            readFully(input, payload)
            if (mask != null) {
                payload.indices.forEach { index ->
                    payload[index] = (payload[index].toInt() xor (mask[index % 4].toInt() and 0xff)).toByte()
                }
            }

            if (opcode >= 0x8) {
                require(fin && payload.size <= 125) { "invalid WebSocket control frame" }
                when (opcode) {
                    OPCODE_CLOSE -> return null
                    OPCODE_PING -> writeWebSocketFrame(output, OPCODE_PONG, payload)
                }
                continue
            }
            if (messageOpcode == -1) {
                require(opcode == OPCODE_TEXT || opcode == OPCODE_BINARY) { "invalid WebSocket message opcode" }
                messageOpcode = opcode
            } else {
                require(opcode == OPCODE_CONTINUATION) { "invalid fragmented WebSocket message" }
            }
            require(message.size().toLong() + payload.size <= PORTABLE_MAX_WEBSOCKET_MESSAGE_BYTES) {
                "portable WebSocket message exceeds 32 MiB"
            }
            message.write(payload)
            if (fin) return WebSocketMessage(messageOpcode, message.toByteArray())
        }
    }

    // Masking keys only need per-connection uniqueness on this loopback dev
    // socket. Seeding one SplitMix64 stream from SecureRandom once avoids a
    // SecureRandom call (and its occasional native seeding stall) on every
    // frame — including the ack the server times hot reload by.
    private val maskSeed = AtomicLong(
        java.nio.ByteBuffer.wrap(ByteArray(8).also(SecureRandom()::nextBytes))
            .order(java.nio.ByteOrder.LITTLE_ENDIAN).long,
    )

    private fun nextMask(): ByteArray {
        var z = maskSeed.addAndGet(0x9E3779B97F4A7C15uL.toLong())
        z = (z xor (z ushr 30)) * 0xBF58476D1CE4E5B9uL.toLong()
        z = (z xor (z ushr 27)) * 0x94D049BB133111EBuL.toLong()
        z = z xor (z ushr 31)
        return byteArrayOf(
            (z ushr 24).toByte(), (z ushr 16).toByte(), (z ushr 8).toByte(), z.toByte(),
        )
    }

    private fun writeWebSocketFrame(output: BufferedOutputStream, opcode: Int, payload: ByteArray) {
        synchronized(output) {
            val mask = nextMask()
            output.write(0x80 or opcode)
            when {
                payload.size < 126 -> output.write(0x80 or payload.size)
                payload.size <= 0xffff -> {
                    output.write(0x80 or 126)
                    output.write(payload.size ushr 8)
                    output.write(payload.size)
                }
                else -> {
                    output.write(0x80 or 127)
                    for (shift in 56 downTo 0 step 8) output.write(payload.size.toLong().ushr(shift).toInt())
                }
            }
            output.write(mask)
            payload.indices.forEach { index ->
                output.write(payload[index].toInt() xor (mask[index % 4].toInt() and 0xff))
            }
            output.flush()
        }
    }

    private fun readByte(input: BufferedInputStream): Int {
        val value = input.read()
        if (value < 0) throw EOFException("WebSocket frame ended early")
        return value and 0xff
    }

    private fun readFully(input: BufferedInputStream, destination: ByteArray) {
        var offset = 0
        while (offset < destination.size) {
            val count = input.read(destination, offset, destination.size - offset)
            if (count < 0) throw EOFException("WebSocket frame ended early")
            offset += count
        }
    }

    private data class WebSocketMessage(val opcode: Int, val payload: ByteArray)

    private class PortableHandshakeException(message: String) : IllegalStateException(message)

    companion object {
        const val TAG = "NexaPortableDev"
        const val OPCODE_CONTINUATION = 0x0
        const val OPCODE_TEXT = 0x1
        const val OPCODE_BINARY = 0x2
        const val OPCODE_CLOSE = 0x8
        const val OPCODE_PING = 0x9
        const val OPCODE_PONG = 0xA
        const val WEBSOCKET_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"

        fun helloMessage(token: String, protocolVersion: Int, devIrFormatVersion: Int): String =
            "{\"type\":\"hello\",\"payload\":{" +
                "\"protocol_version\":$protocolVersion," +
                "\"dev_ir_format_version\":$devIrFormatVersion," +
                "\"session_token\":${quoteJson(token)}," +
                "\"target\":\"android\",\"update_formats\":[\"$PORTABLE_UPDATE_FORMAT\"]}}"

        fun acknowledgeMessage(revision: String): String =
            "{\"type\":\"acknowledge\",\"payload\":{\"revision\":${quoteJson(revision)}}}"

        fun requestFullModuleMessage(): String = "{\"type\":\"request_full_module\"}"

        fun framePresentedMessage(revision: String, frameId: Long): String =
            "{\"type\":\"frame_presented\",\"payload\":{" +
                "\"revision\":${quoteJson(revision)},\"frame_id\":$frameId}}"

        internal fun validateWelcome(welcome: NexaPortableWelcome, protocolVersion: Int, devIrFormatVersion: Int) {
            if (welcome.protocolVersion != protocolVersion) {
                throw IllegalStateException("portable dev server protocol version mismatch")
            }
            if (welcome.devIrFormatVersion != devIrFormatVersion) {
                throw IllegalStateException("portable dev server Dev IR format version mismatch")
            }
            if (welcome.updateFormat != PORTABLE_UPDATE_FORMAT) {
                throw IllegalStateException("portable dev server did not accept program_delta_v1")
            }
        }

        /**
         * Explicit selection outcome for a Welcome. Version mismatches stay
         * hard handshake errors (the Dev IR host shares those versions); a
         * compatible Welcome that does not select the portable format yields
         * the Dev IR fallback diagnostic instead of a silent downgrade.
         */
        internal fun fallbackReasonFor(
            welcome: NexaPortableWelcome,
            protocolVersion: Int,
            devIrFormatVersion: Int,
        ): String? {
            if (welcome.protocolVersion != protocolVersion ||
                welcome.devIrFormatVersion != devIrFormatVersion
            ) {
                return null
            }
            if (welcome.updateFormat == PORTABLE_UPDATE_FORMAT) return null
            val selected = welcome.updateFormat.ifEmpty { "dev_ir" }
            return "The Nexa development server selected $selected instead of " +
                "$PORTABLE_UPDATE_FORMAT; using the Dev IR runtime."
        }

        private fun quoteJson(value: String): String = buildString {
            append('"')
            value.forEach { character ->
                when (character) {
                    '"' -> append("\\\"")
                    '\\' -> append("\\\\")
                    '\b' -> append("\\b")
                    '\u000c' -> append("\\f")
                    '\n' -> append("\\n")
                    '\r' -> append("\\r")
                    '\t' -> append("\\t")
                    else -> if (character < ' ') {
                        append("\\u%04x".format(character.code))
                    } else {
                        append(character)
                    }
                }
            }
            append('"')
        }
    }
}

/** Renders the pending portable candidate and confirms it after its first draw. */
@Composable
internal fun NexaPortableDevHost(
    connection: NexaPortableDevConnection,
    receiver: NexaPortableDevReceiver,
    devIRFallback: @Composable (reason: String) -> Unit = { reason ->
        NexaPortableDevFallbackNotice(reason)
    },
) {
    val fallbackReason = connection.fallbackReason
    if (fallbackReason != null) {
        devIRFallback(fallbackReason)
        return
    }
    val session = receiver.presentedSession
    val pendingRevision = receiver.pendingRevision
    val actionScope = rememberCoroutineScope()
    val scheduledRevision = remember(connection, receiver) {
        AtomicReference<NexaPortableMountSchedule?>(null)
    }
    Box(
        Modifier.fillMaxSize().drawWithContent {
            drawContent()
            if (pendingRevision == null) {
                scheduledRevision.set(null)
            } else {
                val previous = scheduledRevision.get()
                if (previous?.revision != pendingRevision) {
                    val next = NexaPortableMountSchedule(pendingRevision)
                    if (scheduledRevision.compareAndSet(previous, next)) {
                        // Launch on the composition scope (Main): confirm
                        // suspends into its own IO/Default hops for the
                        // commit, so landing on Dispatchers.Default here
                        // only added emulator scheduling variance between
                        // the draw fence and the ack.
                        actionScope.launch {
                            if (!connection.confirmMountedCandidate(pendingRevision)) {
                                scheduledRevision.compareAndSet(next, null)
                            }
                        }
                    }
                }
            }
        },
    ) {
        if (session == null) {
            Text("Connecting to Nexa portable host…")
        } else {
            NexaPortableAppHost(
                program = session.program,
                bindings = session.bindingState,
                dispatch = { functionId, mountedInstance, cancellationScope ->
                    actionScope.launch(Dispatchers.Default) {
                        session.dispatch(functionId, mountedInstance, cancellationScope)
                    }
                },
            )
        }
        receiver.lastRejection?.let { rejection ->
            Text(
                "Portable update rejected (${rejection.reason}). " +
                    "The previous program remains mounted.",
                modifier = Modifier.align(Alignment.TopCenter).padding(12.dp),
            )
        }
    }
}

/**
 * Default explicit fallback surface when no Dev IR root is supplied. It never
 * pretends a portable program is mounted: the reason stays visible until the
 * host switches to the Dev IR runtime.
 */
@Composable
internal fun NexaPortableDevFallbackNotice(reason: String) {
    Box(Modifier.fillMaxSize()) {
        Text(
            "Portable update unavailable.\n$reason",
            modifier = Modifier.align(Alignment.TopCenter).padding(12.dp),
        )
    }
}

/**
 * Wraps a Dev IR root with the fallback diagnostic so the reason stays visible
 * whenever the portable host falls back. Hosts that can render both runtimes
 * should pass `{ reason -> NexaPortableDevFallback(reason) { NexaDevRuntimeRoot(...) } }`.
 */
@Composable
internal fun NexaPortableDevFallback(
    reason: String,
    content: @Composable () -> Unit,
) {
    Box(Modifier.fillMaxSize()) {
        content()
        Text(
            reason,
            modifier = Modifier.align(Alignment.TopCenter).padding(12.dp),
        )
    }
}

/**
 * Android counterpart of the iOS `NexaPortableDevRuntimeRoot`. Portable
 * selection is the default: it owns the typed receiver/connection and renders
 * the mounted session. If the server does not negotiate `program_delta_v1`, or
 * the program is outside the portable subset, [devIRFallback] is rendered with
 * the reason instead (the default notice keeps the diagnostic explicit).
 */
@Composable
internal fun NexaPortableDevRuntimeRoot(
    serverURL: String,
    sessionToken: String,
    protocolVersion: Int,
    devIrFormatVersion: Int,
    devIRFallback: @Composable (reason: String) -> Unit = { reason ->
        NexaPortableDevFallbackNotice(reason)
    },
) {
    val receiver = remember { NexaPortableDevReceiver() }
    val connection = remember(serverURL, sessionToken, protocolVersion, devIrFormatVersion) {
        NexaPortableDevConnection(receiver, protocolVersion, devIrFormatVersion)
    }
    DisposableEffect(connection, receiver) {
        connection.connect(serverURL, sessionToken)
        onDispose {
            connection.disconnect()
            // close() is suspending and this effect is leaving composition,
            // so use an independent scope instead of the cancelled remember
            // scope.
            CoroutineScope(Dispatchers.Default).launch { receiver.close() }
        }
    }
    NexaPortableDevHost(connection, receiver, devIRFallback)
}
