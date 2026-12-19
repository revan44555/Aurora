package io.github.artcraftandroid.capcraft.agent

import android.content.Context

/**
 * Whether assistants may change projects. Off by default: until the user turns it on in
 * Me > Settings, every tool that edits answers with a plain refusal and only the reading tools work.
 */
object AgentPermissions {
    private const val FILE = "aurora-settings"
    private const val KEY = "agent_edit"

    fun canEdit(context: Context): Boolean =
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).getBoolean(KEY, false)

    fun setCanEdit(context: Context, on: Boolean) {
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).edit().putBoolean(KEY, on).apply()
    }
}
