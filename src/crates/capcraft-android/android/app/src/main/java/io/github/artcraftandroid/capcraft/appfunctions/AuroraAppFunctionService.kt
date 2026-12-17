package io.github.artcraftandroid.capcraft.appfunctions

import androidx.annotation.RequiresApi
import androidx.appfunctions.AppFunctionAppUnknownException
import androidx.appfunctions.AppFunctionDeclaration
import androidx.appfunctions.AppFunctionSerializable
import androidx.appfunctions.AppFunctionService
import androidx.appfunctions.AppFunctionServiceEntryPoint
import io.github.artcraftandroid.capcraft.CapCraftApplication
import io.github.artcraftandroid.capcraft.core.listProjects as listSavedProjects
import io.github.artcraftandroid.capcraft.engine.Threads
import kotlinx.coroutines.withContext

/** One saved project, as much of it as an assistant needs: no paths, no media. */
@AppFunctionSerializable(isDescribedByKDoc = true)
data class AuroraProject(
    /** The project's title; empty when it has none. */
    val name: String,
    /** Length of the edited timeline, in seconds. */
    val durationSeconds: Double,
    /** When the project last changed, in milliseconds since the Unix epoch. */
    val modifiedMs: Long,
)

/**
 * What system AI assistants may ask Aurora. Read-only on purpose: nothing here edits, exports
 * or deletes. Every function starts switched off ([AgentAccess] turns them on from Me > Settings).
 */
@RequiresApi(36)
@AppFunctionServiceEntryPoint(
    serviceName = "AuroraAppFunctionService",
    appFunctionXmlFileName = "aurora_app_function_service",
)
abstract class AuroraBaseAppFunctionService : AppFunctionService() {
    /**
     * Lists the video projects saved in Aurora, most recently edited first.
     *
     * @param limit How many projects to return, from 1 to 50. Pass 0 to get the default of 10.
     * @return The projects, newest edit first. Empty when there are none.
     */
    @AppFunctionDeclaration(isEnabled = false, isDescribedByKDoc = true)
    suspend fun listProjects(limit: Int): List<AuroraProject> {
        val app = application as CapCraftApplication
        app.engine.await().getOrElse { throw AppFunctionAppUnknownException("Aurora could not start its editing engine") }
        val count = if (limit <= 0) 10 else limit.coerceAtMost(50)
        return withContext(Threads.commands) { runCatching { listSavedProjects() }.getOrDefault(emptyList()) }
            .take(count)
            .map { AuroraProject(it.name, it.durationUs / 1_000_000.0, it.modifiedMs) }
    }
}
