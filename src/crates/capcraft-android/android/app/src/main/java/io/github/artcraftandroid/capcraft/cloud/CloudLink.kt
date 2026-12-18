package io.github.artcraftandroid.capcraft.cloud

import android.content.Context
import android.util.Log
import io.github.artcraftandroid.capcraft.mcp.LIMIT_DESCRIPTION
import io.github.artcraftandroid.capcraft.mcp.LIST_PROJECTS_DESCRIPTION
import io.github.artcraftandroid.capcraft.mcp.projectsJson
import java.security.SecureRandom
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

enum class CloudStatus { Off, Connecting, Connected }

/**
 * The optional cloud link (Me > Settings): lets Claude's custom connector reach Aurora through a
 * relay server the user hosts. Everything else in Aurora stays on the phone; this is the one part
 * that needs the internet, it is off by default, and it only dials out, to the address the user
 * typed in.
 *
 * While on, the phone keeps one WebSocket open to `<relay>/device/<connectorKey>`, proving itself
 * with `deviceKey`. The relay forwards Claude's tool calls down that socket and the answers come
 * back up it. Read-only, and only the tools in [TOOLS]. It runs inside the app's process, so keep
 * Aurora open while it is in use.
 */
object CloudLink {
    private const val TAG = "AuroraCloud"
    private const val FILE = "aurora-settings"
    private const val KEY_ON = "cloud_link"
    private const val KEY_RELAY = "cloud_relay"
    private const val KEY_DEVICE = "cloud_device_key"
    private const val KEY_CONNECTOR = "cloud_connector_key"
    private const val MAX_FRAME_CHARS = 256 * 1024
    private const val KEEP_ALIVE_MS = 5 * 60 * 1000L
    private const val FIRST_RETRY_MS = 2_000L
    private const val LAST_RETRY_MS = 60_000L

    /** The only tools the relay may ask for, whatever it sends. */
    private val TOOLS = setOf("list_projects")

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val client = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .pingInterval(25, TimeUnit.SECONDS)
        .build()
    private val statusFlow = MutableStateFlow(CloudStatus.Off)
    private var job: Job? = null

    val status: StateFlow<CloudStatus> = statusFlow.asStateFlow()

    private fun prefs(context: Context) = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    fun isOn(context: Context): Boolean = prefs(context).getBoolean(KEY_ON, false)

    /**
     * Turns a typed relay address into `https://host[:port]`, or null when it is not one. Only
     * https is accepted, and no path, query or login: the relay's paths are fixed.
     */
    fun normalizeRelay(input: String): String? {
        val text = input.trim().trimEnd('/')
        if (text.isEmpty()) return null
        val url = (if ("://" in text) text else "https://$text").toHttpUrlOrNull() ?: return null
        if (url.scheme != "https" || url.encodedPath != "/" || url.query != null || url.fragment != null) return null
        if (url.username.isNotEmpty() || url.password.isNotEmpty()) return null
        return "https://" + url.host + (if (url.port != 443) ":" + url.port else "")
    }

    fun relayUrl(context: Context): String? = prefs(context).getString(KEY_RELAY, null)?.let(::normalizeRelay)

    /** Keeps a new relay address, and reconnects to it when the link is on. False if it is not valid. */
    fun setRelayUrl(context: Context, input: String): Boolean {
        val relay = normalizeRelay(input) ?: return false
        prefs(context).edit().putString(KEY_RELAY, relay).apply()
        if (isOn(context)) start(context.applicationContext)
        return true
    }

    /** The address to give Claude's "Add custom connector": the relay's address plus the secret path. */
    fun connectorUrl(context: Context): String? = relayUrl(context)?.let { "$it/mcp/${secret(context, KEY_CONNECTOR)}" }

    /** Makes new secrets: the old connector address stops working at once. */
    fun resetPairing(context: Context) {
        prefs(context).edit().remove(KEY_DEVICE).remove(KEY_CONNECTOR).apply()
        if (isOn(context)) start(context.applicationContext)
    }

    /** Called when the process starts: brings the link back if the user left it on. */
    fun restore(context: Context) {
        val app = context.applicationContext
        if (isOn(app) && relayUrl(app) != null) start(app)
    }

    /** Switches the link on or off and keeps the choice. False when it cannot be on yet: no relay address. */
    fun set(context: Context, on: Boolean): Boolean {
        val app = context.applicationContext
        if (on && relayUrl(app) == null) return false
        prefs(app).edit().putBoolean(KEY_ON, on).apply()
        if (on) start(app) else stop()
        return true
    }

    /** 32 random bytes as 64 hex characters, made once and kept in the app's private storage. */
    private fun secret(context: Context, name: String): String {
        val prefs = prefs(context)
        prefs.getString(name, null)?.let { return it }
        val bytes = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val fresh = bytes.joinToString("") { "%02x".format(it) }
        prefs.edit().putString(name, fresh).apply()
        return fresh
    }

    @Synchronized
    private fun start(app: Context) {
        job?.cancel()
        statusFlow.value = CloudStatus.Connecting
        job = scope.launch { keepConnected(app) }
    }

    @Synchronized
    private fun stop() {
        job?.cancel()
        job = null
        statusFlow.value = CloudStatus.Off
    }

    /** Connects, and reconnects with a growing pause until the job is cancelled. */
    private suspend fun keepConnected(app: Context) {
        val relay = relayUrl(app) ?: return
        val connectorKey = secret(app, KEY_CONNECTOR)
        val deviceKey = secret(app, KEY_DEVICE)
        var pause = FIRST_RETRY_MS
        while (true) {
            statusFlow.value = CloudStatus.Connecting
            val closed = CompletableDeferred<Unit>()
            var opened = false
            var keepAlive: Job? = null
            val request = Request.Builder()
                .url("$relay/device/$connectorKey")
                .header("Authorization", "Bearer $deviceKey")
                .build()
            val socket = client.newWebSocket(
                request,
                object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        opened = true
                        statusFlow.value = CloudStatus.Connected
                        webSocket.send(helloMessage())
                        // A free relay host sleeps when it hears nothing for a while.
                        keepAlive = scope.launch {
                            while (isActive) {
                                delay(KEEP_ALIVE_MS)
                                webSocket.send("""{"type":"ping"}""")
                            }
                        }
                    }

                    override fun onMessage(webSocket: WebSocket, text: String) {
                        if (text.length <= MAX_FRAME_CHARS) scope.launch { answer(app, webSocket, text) }
                    }

                    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                        webSocket.close(1000, null)
                    }

                    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                        closed.complete(Unit)
                    }

                    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                        Log.w(TAG, "The relay connection failed: ${t.javaClass.simpleName}")
                        closed.complete(Unit)
                    }
                },
            )
            try {
                closed.await()
            } finally {
                keepAlive?.cancel()
                socket.cancel()
            }
            pause = if (opened) FIRST_RETRY_MS else (pause * 2).coerceAtMost(LAST_RETRY_MS)
            statusFlow.value = CloudStatus.Connecting
            delay(pause)
        }
    }

    /** What the phone tells the relay it can do, sent right after connecting. */
    private fun helloMessage(): String = buildJsonObject {
        put("type", "hello")
        put("version", 1)
        put(
            "tools",
            buildJsonArray {
                add(
                    buildJsonObject {
                        put("name", "list_projects")
                        put("description", LIST_PROJECTS_DESCRIPTION)
                        put(
                            "inputSchema",
                            buildJsonObject {
                                put("type", "object")
                                put(
                                    "properties",
                                    buildJsonObject {
                                        put(
                                            "limit",
                                            buildJsonObject {
                                                put("type", "integer")
                                                put("description", LIMIT_DESCRIPTION)
                                            },
                                        )
                                    },
                                )
                            },
                        )
                        put(
                            "annotations",
                            buildJsonObject {
                                put("readOnlyHint", true)
                                put("openWorldHint", false)
                            },
                        )
                    },
                )
            },
        )
    }.toString()

    /** Runs one call the relay forwarded and sends the answer back on the same socket. */
    private suspend fun answer(app: Context, socket: WebSocket, frame: String) {
        val message = try {
            Json.parseToJsonElement(frame).jsonObject
        } catch (e: Exception) {
            return
        }
        if (message["type"]?.jsonPrimitive?.contentOrNull != "call") return
        val id = message["id"]?.jsonPrimitive?.contentOrNull ?: return
        val tool = message["tool"]?.jsonPrimitive?.contentOrNull
        val arguments = message["arguments"] as? JsonObject

        var failed = false
        val text = when {
            tool !in TOOLS -> {
                failed = true
                "Aurora has no tool by that name."
            }
            else -> try {
                projectsJson(app, (arguments?.get("limit") as? JsonPrimitive)?.intOrNull ?: 0)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                failed = true
                "Aurora could not read its projects."
            }
        }
        socket.send(
            buildJsonObject {
                put("type", "result")
                put("id", id)
                put("isError", failed)
                put(
                    "content",
                    buildJsonArray {
                        add(
                            buildJsonObject {
                                put("type", "text")
                                put("text", text)
                            },
                        )
                    },
                )
            }.toString(),
        )
    }
}
