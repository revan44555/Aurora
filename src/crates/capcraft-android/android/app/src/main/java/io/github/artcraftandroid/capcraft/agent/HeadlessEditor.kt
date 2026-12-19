package io.github.artcraftandroid.capcraft.agent

import android.content.Context
import io.github.artcraftandroid.capcraft.CapCraftApplication
import io.github.artcraftandroid.capcraft.core.MobileSession
import io.github.artcraftandroid.capcraft.core.clearPlayback
import io.github.artcraftandroid.capcraft.engine.Threads
import io.github.artcraftandroid.capcraft.engine.redactLog
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Opens a project for an assistant without the editor screen: one editing session, kept for a short
 * while so a run of edits (and an undo) share it, then closed.
 *
 * The engine has one playback state for the whole app, so an assistant never works while the
 * editor is open: the editor tells this object when it opens and closes a project, and every call
 * here refuses while an editor session exists. Everything that touches a session runs on
 * [Threads.commands], the same one-at-a-time lane the editor uses.
 */
object HeadlessEditor {
    private const val IDLE_MS = 120_000L

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private val editorOpen: MutableSet<String> = ConcurrentHashMap.newKeySet()

    // the next four are touched only on Threads.commands
    private var openPath: String? = null
    private var session: MobileSession? = null
    private var backedUp = false
    private var idle: Job? = null

    /** The editor is about to open [path]. Call on [Threads.commands], before opening the session. */
    fun editorOpening(path: String) {
        closeCurrent()
        editorOpen += path
    }

    /** The editor has closed [path]. */
    fun editorClosed(path: String) {
        editorOpen -= path
    }

    /** Whether the editor has a project open right now. */
    fun editorIsOpen(): Boolean = editorOpen.isNotEmpty()

    /** Waits for the editing engine to be ready. */
    suspend fun ready(app: Context) {
        (app.applicationContext as CapCraftApplication).engine.await()
            .getOrElse { throw ToolFailure("Aurora could not start its editing engine.") }
    }

    /**
     * Runs [block] on [path]'s session. When [mutates], the project's document is backed up before
     * the first change of a session and saved after every change.
     */
    suspend fun <T> run(app: Context, path: String, mutates: Boolean, block: (MobileSession) -> T): T {
        ready(app)
        return withContext(Threads.commands) {
            refuseIfEditorOpen()
            val current = sessionFor(path)
            if (mutates && !backedUp) {
                Backups.snapshot(File(path))
                backedUp = true
            }
            val result = try {
                block(current)
            } catch (e: ToolFailure) {
                throw e
            } catch (e: Exception) {
                throw ToolFailure(describe(e))
            }
            if (mutates) {
                try {
                    current.save()
                } catch (e: Exception) {
                    throw ToolFailure("The change was made but could not be saved: " + describe(e))
                }
            }
            armIdle()
            result
        }
    }

    /**
     * Runs [block] with no session open on [path]: for changes to the project's folder itself
     * (rename, copy, restore a backup) that a live session would overwrite.
     */
    suspend fun <T> exclusive(app: Context, path: String, block: () -> T): T {
        ready(app)
        return withContext(Threads.commands) {
            refuseIfEditorOpen()
            if (openPath == path) closeCurrent()
            try {
                block()
            } catch (e: ToolFailure) {
                throw e
            } catch (e: Exception) {
                throw ToolFailure(describe(e))
            }
        }
    }

    private fun refuseIfEditorOpen() {
        if (editorOpen.isNotEmpty()) {
            throw ToolFailure("Aurora's editor is open. Ask the user to go back to the Home screen, then try again.")
        }
    }

    private fun sessionFor(path: String): MobileSession {
        val existing = session
        if (existing != null && openPath == path) return existing
        closeCurrent()
        val opened = try {
            MobileSession.open(path)
        } catch (e: Exception) {
            throw ToolFailure("Aurora could not open that project: " + describe(e))
        }
        session = opened
        openPath = path
        backedUp = false
        return opened
    }

    private fun closeCurrent() {
        idle?.cancel()
        idle = null
        val open = session ?: return
        session = null
        openPath = null
        runCatching { clearPlayback() }
        runCatching { open.destroy() }
    }

    private fun armIdle() {
        idle?.cancel()
        idle = scope.launch {
            delay(IDLE_MS)
            withContext(Threads.commands) { closeCurrent() }
        }
    }

    private fun describe(error: Exception): String =
        redactLog((error.message ?: error.javaClass.simpleName).take(200))
}
