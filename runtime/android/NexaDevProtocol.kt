package __NEXA_PACKAGE__

import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Base64
import org.json.JSONArray
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

internal class NexaDevSocketClient(
    private val serverURL: String,
    private val token: String,
    private val store: NexaDevStateStore,
) {
    private val active = AtomicBoolean(false)
    private val started = AtomicBoolean(false)
    private val connectionLock = Any()
    private val mainHandler = Handler(Looper.getMainLooper())
    private val socketWriter = Executors.newSingleThreadExecutor { task ->
        Thread(task, "nexa-dev-socket-writer").apply { isDaemon = true }
    }
    @Volatile private var currentRevision: String? = null
    /** Canonical worker-side program for typed, copy-on-write delta application. */
    private var typedProgram: NexaDevValue.ObjectValue? = null
    private var workerThread: Thread? = null
    private var connectionSocket: Socket? = null

    fun connect() {
        synchronized(connectionLock) {
            if (!started.compareAndSet(false, true)) return
            active.set(true)
            val worker = Thread({ runConnection() }, "nexa-dev-websocket").apply {
                isDaemon = true
            }
            workerThread = worker
            worker.start()
        }
    }

    fun disconnect() {
        val (socket, worker) = synchronized(connectionLock) {
            active.set(false)
            val socket = connectionSocket
            connectionSocket = null
            socket to workerThread
        }
        runCatching { socket?.close() }
        worker?.interrupt()
        socketWriter.shutdownNow()
    }

    private fun runConnection() {
        var retryDelayMs = 50L
        try {
            while (active.get()) {
                try {
                    connectOnce { retryDelayMs = 50L }
                } catch (error: Exception) {
                    if (active.get()) android.util.Log.e("NexaDevRuntime", "Dev connection ended; retrying", error)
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
        } finally {
            val socket = synchronized(connectionLock) {
                if (workerThread === Thread.currentThread()) workerThread = null
                val socket = connectionSocket
                connectionSocket = null
                socket
            }
            runCatching { socket?.close() }
        }
    }

    private fun connectOnce(onConnected: () -> Unit) {
        val parsed = Uri.parse(serverURL)
        val host = parsed.host ?: return
        val port = if (parsed.port > 0) parsed.port else 80
        val socket = Socket()
        val registered = synchronized(connectionLock) {
            if (!active.get()) {
                false
            } else {
                connectionSocket = socket
                true
            }
        }
        if (!registered) {
            socket.close()
            return
        }
        try {
            socket.connect(InetSocketAddress(host, port), CONNECT_TIMEOUT_MS)
            socket.tcpNoDelay = true
            val input = BufferedInputStream(socket.getInputStream())
            val output = BufferedOutputStream(socket.getOutputStream())
            val keyBytes = ByteArray(16).also(SecureRandom()::nextBytes)
            val key = Base64.encodeToString(keyBytes, Base64.NO_WRAP)
            output.write("GET / HTTP/1.1\r\nHost: $host:$port\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: $key\r\nSec-WebSocket-Version: 13\r\n\r\n".toByteArray())
            output.flush()
            val response = readHttpHeaders(input)
            val expected = Base64.encodeToString(
                MessageDigest.getInstance("SHA-1").digest((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").toByteArray()),
                Base64.NO_WRAP,
            )
            require(response.startsWith("HTTP/1.1 101") && response.contains("Sec-WebSocket-Accept: $expected", ignoreCase = true)) {
                "Nexa dev server rejected WebSocket upgrade"
            }
            onConnected()
            sendFrame(output, 0x1, JSONObject()
                .put(NexaDevKeys.TYPE, NexaDevKeys.MSG_HELLO)
                .put(NexaDevKeys.PAYLOAD, JSONObject()
                    .put(NexaDevKeys.PROTOCOL_VERSION, NexaDevSchema.PROTOCOL_VERSION)
                    .put(NexaDevKeys.DEV_IR_FORMAT_VERSION, NexaDevSchema.DEV_IR_FORMAT_VERSION)
                    .put(NexaDevKeys.SESSION_TOKEN, token)
                    .put(NexaDevKeys.TARGET, NexaDevSchema.TARGET_PLATFORM))
                .toString())
            val editorHandler: (NexaDevDiagnostic) -> Unit = { diagnostic ->
                sendFrameAsync(output, JSONObject()
                        .put(NexaDevKeys.TYPE, NexaDevKeys.MSG_OPEN_IN_EDITOR)
                        .put(NexaDevKeys.PAYLOAD, JSONObject()
                            .put(NexaDevKeys.FILE, diagnostic.file)
                            .put(NexaDevKeys.LINE, diagnostic.line)
                            .put(NexaDevKeys.COLUMN, diagnostic.column))
                        .toString(), "open-in-editor")
            }
            store.openEditorHandler = editorHandler
            val frameHandler: (String, Long) -> Unit = { revision, frameId ->
                sendFrameAsync(output, JSONObject()
                        .put(NexaDevKeys.TYPE, NexaDevKeys.MSG_FRAME_PRESENTED)
                        .put(NexaDevKeys.PAYLOAD, JSONObject()
                            .put(NexaDevKeys.REVISION, revision)
                            .put(NexaDevKeys.FRAME_ID, frameId))
                        .toString(), "frame-presented")
            }
            store.frameFence.onPresented = frameHandler
            try {
                while (active.get()) {
                    val frame = readFrame(input) ?: break
                    when (frame.first) {
                        0x1 -> handle(frame.second.toString(Charsets.UTF_8), output)
                        0x2 -> handleProgramFrame(frame.second, output)
                        0x8 -> break
                        0x9 -> sendFrame(output, 0xA, frame.second)
                    }
                }
            } finally {
                if (store.openEditorHandler === editorHandler) store.openEditorHandler = null
                if (store.frameFence.onPresented === frameHandler) store.frameFence.onPresented = null
            }
        } finally {
            synchronized(connectionLock) {
                if (connectionSocket === socket) connectionSocket = null
            }
            socket.close()
        }
    }

    private fun handle(text: String, output: BufferedOutputStream) {
        val envelope = JSONObject(text)
        val payload = envelope.optJSONObject(NexaDevKeys.PAYLOAD) ?: return
        when (envelope.optString(NexaDevKeys.TYPE)) {
            NexaDevKeys.MSG_WELCOME -> {
                val serverProtocol = payload.optInt(NexaDevKeys.PROTOCOL_VERSION, -1)
                val serverFormat = payload.optInt(NexaDevKeys.DEV_IR_FORMAT_VERSION, -1)
                if (serverProtocol != NexaDevSchema.PROTOCOL_VERSION || serverFormat != NexaDevSchema.DEV_IR_FORMAT_VERSION) {
                    val message = "Incompatible dev server (protocol v$serverProtocol, Dev IR v$serverFormat; host supports protocol v${NexaDevSchema.PROTOCOL_VERSION}, Dev IR v${NexaDevSchema.DEV_IR_FORMAT_VERSION}). Rebuild the dev host."
                    android.util.Log.e("NexaDevRuntime", message)
                    mainHandler.post {
                        store.publishDiagnostics(listOf(NexaDevDiagnostic("<dev-protocol>", 1, 1, message)))
                    }
                    runCatching { connectionSocket?.close() }
                    return
                }
            }
            NexaDevKeys.MSG_REBUILD_REQUIRED -> {
                val message = payload.optString(NexaDevKeys.REASON, "Dev host rebuild required.")
                android.util.Log.e("NexaDevRuntime", message)
                mainHandler.post {
                    store.publishDiagnostics(listOf(NexaDevDiagnostic("<dev-protocol>", 1, 1, message)))
                }
            }
            NexaDevKeys.MSG_DIAGNOSTICS -> {
                val entries = payload.optJSONArray(NexaDevKeys.MSG_DIAGNOSTICS) ?: JSONArray()
                val messages = (0 until entries.length()).map { index ->
                    val diagnostic = entries.optJSONObject(index) ?: JSONObject()
                    NexaDevDiagnostic(
                        file = diagnostic.optString(NexaDevKeys.FILE, "<unknown>"),
                        line = diagnostic.optInt(NexaDevKeys.LINE, 1).coerceAtLeast(1),
                        column = diagnostic.optInt(NexaDevKeys.COLUMN, 1).coerceAtLeast(1),
                        message = diagnostic.optString(NexaDevKeys.MESSAGE, "compile error"),
                    )
                }
                mainHandler.post { store.publishDiagnostics(messages) }
            }
            NexaDevKeys.MSG_RESTART -> mainHandler.post { store.hotRestart() }
            NexaDevKeys.MSG_PERFORMANCE_OVERLAY -> {
                val enabled = payload.optBoolean(NexaDevKeys.ENABLED, false)
                mainHandler.post { store.performanceOverlayEnabled = enabled }
            }
            NexaDevKeys.MSG_RUNTIME_TRACE -> {
                val enabled = payload.optBoolean(NexaDevKeys.ENABLED, false)
                mainHandler.post { store.runtimeTraceEnabled = enabled }
            }
            NexaDevKeys.MSG_FRAME_FENCE -> {
                val enabled = payload.optBoolean(NexaDevKeys.ENABLED, false)
                mainHandler.post {
                    store.frameFence.enabled = enabled
                    if (!enabled) store.frameFence.reset()
                }
            }
        }
    }

    private fun onMainAndWait(update: () -> Unit) {
        val completed = CountDownLatch(1)
        var failure: Throwable? = null
        if (!mainHandler.post {
                try {
                    update()
                } catch (error: Throwable) {
                    failure = error
                } finally {
                    completed.countDown()
                }
            }
        ) {
            throw IllegalStateException("Nexa DevRuntime main thread is unavailable")
        }
        if (!completed.await(10, TimeUnit.SECONDS)) {
            throw IllegalStateException("Nexa DevRuntime update timed out on the main thread")
        }
        failure?.let { throw it }
    }

    private fun requestSnapshot(output: BufferedOutputStream) {
        sendFrame(output, 0x1, JSONObject().put(NexaDevKeys.TYPE, NexaDevKeys.MSG_REQUEST_FULL_MODULE).toString())
    }

    private fun handleProgramFrame(bytes: ByteArray, output: BufferedOutputStream) {
        val frame = try {
            NexaDevProgramFrame.decode(bytes)
        } catch (error: Exception) {
            android.util.Log.w("NexaDevRuntime", "Rejected invalid program frame", error)
            requestSnapshot(output)
            return
        }
        handle(frame, output)
    }

    private fun handle(frame: NexaDevProgramFrame, output: BufferedOutputStream) {
        when (frame) {
            is NexaDevProgramFrame.IncompatibleFormat -> {
                val message = "Incompatible Dev IR v${frame.version}; host supports v${NexaDevSchema.DEV_IR_FORMAT_VERSION}. Rebuild the dev host."
                android.util.Log.e("NexaDevRuntime", message)
                mainHandler.post {
                    store.publishDiagnostics(listOf(NexaDevDiagnostic("<dev-ir>", 1, 1, message)))
                }
            }
            is NexaDevProgramFrame.Snapshot -> {
                val revision = frame.revision
                val module = frame.module.toWireValue() as JSONObject
                val identities = frame.identities
                val boundRecords = NexaDevProgramPatch.bindNativeProgramRecords(module)
                var committedGeneration = 0
                onMainAndWait {
                    store.installTranslations(frame.translations)
                    store.install(
                        module,
                        identities,
                        boundRecords.nodeKinds,
                        boundRecords.compiled,
                        boundRecords.uncompiled,
                    )
                    NexaDevFontRegistry.install(store.context, frame.fontAssets)
                    store.publishDiagnostics(emptyList())
                    committedGeneration = store.moduleRevision
                    // Arm before returning to the UI loop. Compose can draw
                    // the installed revision immediately after this callback,
                    // so arming on the websocket thread would miss its frame.
                    store.frameFence.arm(revision, committedGeneration)
                }
                currentRevision = revision
                typedProgram = frame.module
                acknowledge(output, revision)
                android.util.Log.i("NexaDevRuntime", "Applied module $revision")
            }
            is NexaDevProgramFrame.Delta -> {
                val base = typedProgram
                val nativeBase = store.snapshotModule()
                if (base == null || nativeBase == null || currentRevision != frame.baseRevision) {
                    requestSnapshot(output)
                    return
                }
                val revision = frame.revision
                val patchStarted = SystemClock.elapsedRealtimeNanos()
                val identities = frame.identities
                val prepared = NexaDevProgramPatch.prepare(
                    base,
                    nativeBase,
                    frame.replacements,
                    frame.removals,
                    frame.orderings,
                    frame.moduleUpdates,
                    frame.functionBodies,
                    hasResourceChanges = frame.resourceReplacements.isNotEmpty() ||
                        frame.resourceRemovals.isNotEmpty() || identities != null,
                )
                if (prepared == null) {
                    requestSnapshot(output)
                    return
                }
                val preparedIdentities = store.preparePatchIdentities(prepared, identities)
                if (preparedIdentities == null) {
                    requestSnapshot(output)
                    return
                }
                val committed = AtomicBoolean(false)
                var committedGeneration = 0
                onMainAndWait {
                    if (store.commitPreparedPatch(
                            prepared,
                            frame.resourceReplacements,
                            frame.resourceRemovals,
                            preparedIdentities,
                        )
                    ) {
                        NexaDevFontRegistry.applyDelta(
                            store.context,
                            frame.resourceReplacements,
                            frame.resourceRemovals,
                        )
                        committedGeneration = store.moduleRevision
                        store.frameFence.arm(revision, committedGeneration)
                        committed.set(true)
                    }
                }
                if (!committed.get()) {
                    requestSnapshot(output)
                    return
                }
                // Resource changes become visible only after the prepared
                // program revision commits. Failed candidates keep the last
                // working fonts and translations intact.
                typedProgram = prepared.typedCandidate
                currentRevision = revision
                acknowledge(output, revision)
                val patchNanos = SystemClock.elapsedRealtimeNanos() - patchStarted
                val patchMs = patchNanos / 1_000_000.0
                android.util.Log.i(
                    "NexaDevRuntime",
                    "Nexa Android dev runtime applied patch $revision (patch work ${String.format(java.util.Locale.US, "%.2f", patchMs)}ms / ${patchNanos / 1000}µs)",
                )
            }
        }
    }

    private fun acknowledge(output: BufferedOutputStream, revision: String) {
        val payload = "{\"${NexaDevKeys.TYPE}\":\"${NexaDevKeys.MSG_ACKNOWLEDGE}\",\"${NexaDevKeys.PAYLOAD}\":{\"${NexaDevKeys.REVISION}\":\"$revision\"}}"
        sendFrame(output, 0x1, payload)
    }

    private fun readHttpHeaders(input: BufferedInputStream): String {
        val bytes = ArrayList<Byte>()
        while (bytes.size < 16_384) {
            val next = input.read()
            if (next < 0) break
            bytes.add(next.toByte())
            val count = bytes.size
            if (count >= 4 && bytes[count - 4] == '\r'.code.toByte() && bytes[count - 3] == '\n'.code.toByte() &&
                bytes[count - 2] == '\r'.code.toByte() && bytes[count - 1] == '\n'.code.toByte()
            ) break
        }
        return bytes.toByteArray().toString(Charsets.ISO_8859_1)
    }

    private fun readFrame(input: BufferedInputStream): Pair<Int, ByteArray>? {
        val first = input.read()
        if (first < 0) return null
        val second = input.read()
        if (second < 0) return null
        var length = (second and 0x7f).toLong()
        if (length == 126L) length = ((input.read().toLong() and 0xff) shl 8) or (input.read().toLong() and 0xff)
        else if (length == 127L) {
            length = 0
            repeat(8) { length = (length shl 8) or (input.read().toLong() and 0xff) }
        }
        require(length <= 32L * 1024L * 1024L) { "Nexa dev frame exceeds 32 MiB" }
        val masked = (second and 0x80) != 0
        val mask = if (masked) ByteArray(4).also { readFully(input, it) } else null
        val payload = ByteArray(length.toInt())
        readFully(input, payload)
        if (mask != null) payload.indices.forEach { index -> payload[index] = (payload[index].toInt() xor mask[index % 4].toInt()).toByte() }
        return (first and 0x0f) to payload
    }

    private fun sendFrame(output: BufferedOutputStream, opcode: Int, text: String) {
        sendFrame(output, opcode, text.toByteArray(Charsets.UTF_8))
    }

    private fun sendFrame(output: BufferedOutputStream, opcode: Int, payload: ByteArray) {
        synchronized(output) {
            val mask = ByteArray(4).also(SecureRandom()::nextBytes)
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
            payload.indices.forEach { index -> output.write(payload[index].toInt() xor mask[index % 4].toInt()) }
            output.flush()
        }
    }

    private fun sendFrameAsync(output: BufferedOutputStream, text: String, messageName: String) {
        runCatching {
            socketWriter.execute {
                if (!active.get()) return@execute
                runCatching { sendFrame(output, 0x1, text) }
                    .onFailure { error ->
                        android.util.Log.e("NexaDevRuntime", "Could not send $messageName", error)
                    }
            }
        }.onFailure { error ->
            android.util.Log.e("NexaDevRuntime", "Could not queue $messageName", error)
        }
    }

    private fun readFully(input: BufferedInputStream, bytes: ByteArray) {
        var offset = 0
        while (offset < bytes.size) {
            val count = input.read(bytes, offset, bytes.size - offset)
            if (count < 0) throw java.io.EOFException("WebSocket frame ended early")
            offset += count
        }
    }

    private companion object {
        const val CONNECT_TIMEOUT_MS = 5_000
    }
}
