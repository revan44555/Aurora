package io.github.artcraftandroid.capcraft.appfunctions

import android.content.Context
import androidx.appfunctions.AppFunctionManager

/**
 * The Me > Settings switch for AI assistant access. Off until the user turns it on; the choice is
 * kept here and the system's own on/off state for each function is made to match it.
 */
object AgentAccess {
    private const val FILE = "aurora-settings"
    private const val KEY = "agent_access"

    private val functions = listOf(AuroraBaseAppFunctionServiceIds.LIST_PROJECTS_ID)

    fun isOn(context: Context): Boolean =
        context.getSharedPreferences(FILE, Context.MODE_PRIVATE).getBoolean(KEY, false)

    /** False on phones whose system has no AppFunctions (below Android 16). */
    suspend fun supported(context: Context): Boolean =
        runCatching { AppFunctionManager.getInstance(context) != null }.getOrDefault(false)

    /** Makes the system's state match the saved choice; true when it does. */
    suspend fun apply(context: Context): Boolean = write(context, isOn(context))

    /** Saves the choice and applies it. Not saved when the system refused, so the switch never lies. */
    suspend fun set(context: Context, on: Boolean): Boolean {
        val done = write(context, on)
        if (done) context.getSharedPreferences(FILE, Context.MODE_PRIVATE).edit().putBoolean(KEY, on).apply()
        return done
    }

    private suspend fun write(context: Context, on: Boolean): Boolean = runCatching {
        val manager = AppFunctionManager.getInstance(context) ?: return false
        val state = if (on) AppFunctionManager.APP_FUNCTION_STATE_ENABLED else AppFunctionManager.APP_FUNCTION_STATE_DISABLED
        functions.forEach { manager.setAppFunctionEnabled(it, state) }
        true
    }.getOrDefault(false)
}
