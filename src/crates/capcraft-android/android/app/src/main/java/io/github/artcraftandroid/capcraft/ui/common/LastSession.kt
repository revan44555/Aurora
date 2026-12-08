package io.github.artcraftandroid.capcraft.ui.common

import android.content.Context
import java.io.File

/**
 * Marks an editor session as open, so a run that dies with one in hand - a
 * crash, a freeze - is known and said on the next one. The editor saves
 * every edit a moment after it is made and again whenever the app goes to
 * the background, so the marker only ever reports a rough ending, never
 * lost work.
 */
object LastSession {
    private const val FILE = "open-session"

    private fun marker(context: Context): File = File(context.filesDir, FILE)

    /** The editor took a project up; if the run dies now, the next one says so. */
    fun opened(context: Context, project: String) {
        runCatching { marker(context).writeText(project, Charsets.UTF_8) }
    }

    /** The editor put the project down cleanly, or the app was left for the background with it saved. */
    fun closed(context: Context) {
        runCatching { marker(context).delete() }
    }

    /** The project the last run left open, if it never put it down; reading spends the marker. */
    fun unfinished(context: Context): String? {
        val file = marker(context)
        val project = runCatching { file.takeIf { it.exists() }?.readText()?.trim() }.getOrNull()
        runCatching { file.delete() }
        return project?.takeIf { it.isNotEmpty() }
    }
}
