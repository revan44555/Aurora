package io.github.artcraftandroid.capcraft.mcp

import android.content.Context
import android.util.Log
import io.github.artcraftandroid.capcraft.CapCraftApplication
import io.github.artcraftandroid.capcraft.core.listProjects as listSavedProjects
import io.github.artcraftandroid.capcraft.engine.Threads
import io.ktor.http.ContentType
import io.ktor.http.HttpHeaders
import io.ktor.http.HttpStatusCode
import io.ktor.server.application.Application
import io.ktor.server.application.createApplicationPlugin
import io.ktor.server.application.install
import io.ktor.server.cio.CIO
import io.ktor.server.engine.EmbeddedServer
import io.ktor.server.engine.embeddedServer
import io.ktor.server.request.header
import io.ktor.server.response.header
import io.ktor.server.response.respondText
import io.modelcontextprotocol.kotlin.sdk.server.Server
import io.modelcontextprotocol.kotlin.sdk.server.ServerOptions
import io.modelcontextprotocol.kotlin.sdk.server.mcpStreamableHttp
import io.modelcontextprotocol.kotlin.sdk.types.CallToolResult
import io.modelcontextprotocol.kotlin.sdk.types.Implementation
import io.modelcontextprotocol.kotlin.sdk.types.ServerCapabilities
import io.modelcontextprotocol.kotlin.sdk.types.TextContent
import io.modelcontextprotocol.kotlin.sdk.types.ToolAnnotations
import io.modelcontextprotocol.kotlin.sdk.types.ToolSchema
import java.security.MessageDigest
import java.security.SecureRandom
import kotlin.time.Duration.Companion.minutes
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

/**
 * The Me > Settings switch for the MCP server. Off until the user turns it on. While on, an MCP
 * server answers on 127.0.0.1 only (a computer reaches it through `adb forward`), and every
 * request must carry the access token kept here. Read-only: nothing it offers edits, exports or
 * deletes. It runs inside the app's process, so keep Aurora open while it is in use.
 */
object McpAccess {
    const val PORT = 8765
    const val URL = "http://127.0.0.1:$PORT/mcp"

    private const val TAG = "AuroraMcp"
    private const val FILE = "aurora-settings"
    private const val KEY_ON = "mcp_server"
    private const val KEY_TOKEN = "mcp_token"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val lock = Mutex()
    private var server: EmbeddedServer<*, *>? = null

    fun isOn(context: Context): Boolean =
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).getBoolean(KEY_ON, false)

    /** The secret a client sends as `Authorization: Bearer <token>`; made once, on first use. */
    fun token(context: Context): String {
        val prefs = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)
        prefs.getString(KEY_TOKEN, null)?.let { return it }
        val bytes = ByteArray(32).also { SecureRandom().nextBytes(it) }
        val fresh = bytes.joinToString("") { "%02x".format(it) }
        prefs.edit().putString(KEY_TOKEN, fresh).apply()
        return fresh
    }

    /** Called when the process starts: brings the server back if the user left it on. */
    fun restore(context: Context) {
        val app = context.applicationContext
        if (isOn(app)) scope.launch { start(app) }
    }

    /** Switches the server on or off and keeps the choice. Not kept when it could not be done. */
    suspend fun set(context: Context, on: Boolean): Boolean {
        val app = context.applicationContext
        val done = if (on) start(app) else stop()
        if (done) app.getSharedPreferences(FILE, Context.MODE_PRIVATE).edit().putBoolean(KEY_ON, on).apply()
        return done
    }

    private suspend fun start(app: Context): Boolean = lock.withLock {
        if (server != null) return@withLock true
        val secret = token(app)
        try {
            val started = withContext(Dispatchers.IO) {
                embeddedServer(CIO, host = "127.0.0.1", port = PORT) { auroraMcp(app, secret) }
                    .also { it.start(wait = false) }
            }
            server = started
            true
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.w(TAG, "The MCP server did not start", e)
            false
        }
    }

    private suspend fun stop(): Boolean = lock.withLock {
        val running = server ?: return@withLock true
        server = null
        withContext(Dispatchers.IO) {
            try {
                running.stop(gracePeriodMillis = 200, timeoutMillis = 1000)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                Log.w(TAG, "The MCP server did not stop cleanly", e)
            }
        }
        true
    }
}

/** The words an assistant sees for the one tool, shared by the USB server and the cloud link. */
internal const val LIST_PROJECTS_DESCRIPTION = "Lists the video projects saved in Aurora, most recently edited first. " +
    "Each has a name, a length in seconds and the time it last changed. Read-only."
internal const val LIMIT_DESCRIPTION = "How many projects to return, 1 to 50. Omit or pass 0 for 10."

private class TokenGuardConfig {
    var token: String = ""
}

/** Turns away every request that does not carry the access token. */
private val TokenGuard = createApplicationPlugin("AuroraTokenGuard", ::TokenGuardConfig) {
    val expected = pluginConfig.token.toByteArray(Charsets.UTF_8)
    onCall { call ->
        val given = call.request.header(HttpHeaders.Authorization)?.removePrefix("Bearer ")?.trim()
        val allowed = given != null && MessageDigest.isEqual(given.toByteArray(Charsets.UTF_8), expected)
        if (!allowed) {
            call.response.header(HttpHeaders.WWWAuthenticate, "Bearer")
            call.respondText("Unauthorized", ContentType.Text.Plain, HttpStatusCode.Unauthorized)
        }
    }
}

private fun Application.auroraMcp(app: Context, secret: String) {
    install(TokenGuard) { token = secret }
    // the library keeps DNS-rebinding protection on: only localhost Host headers are accepted
    mcpStreamableHttp(sessionIdleTimeout = 10.minutes, maxSessions = 8) { createServer(app) }
}

private fun createServer(app: Context): Server {
    val server = Server(
        Implementation(name = "aurora", version = "1"),
        ServerOptions(capabilities = ServerCapabilities(tools = ServerCapabilities.Tools(listChanged = false))),
    )
    server.addTool(
        name = "list_projects",
        description = LIST_PROJECTS_DESCRIPTION,
        inputSchema = ToolSchema(
            properties = buildJsonObject {
                putJsonObject("limit") {
                    put("type", "integer")
                    put("description", LIMIT_DESCRIPTION)
                }
            },
        ),
        toolAnnotations = ToolAnnotations(readOnlyHint = true, openWorldHint = false),
    ) { request ->
        val limit = (request.arguments?.get("limit") as? JsonPrimitive)?.intOrNull ?: 0
        CallToolResult(content = listOf(TextContent(projectsJson(app, limit))))
    }
    return server
}

internal suspend fun projectsJson(app: Context, limit: Int): String {
    val application = app.applicationContext as CapCraftApplication
    application.engine.await().getOrElse { throw IllegalStateException("Aurora could not start its editing engine") }
    val count = if (limit <= 0) 10 else limit.coerceAtMost(50)
    val projects = withContext(Threads.commands) { runCatching { listSavedProjects() }.getOrDefault(emptyList()) }
    return buildJsonArray {
        for (project in projects.take(count)) {
            add(
                buildJsonObject {
                    put("name", project.name)
                    put("durationSeconds", project.durationUs / 1_000_000.0)
                    put("modifiedMs", project.modifiedMs)
                },
            )
        }
    }.toString()
}
