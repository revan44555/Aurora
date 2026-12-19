package io.github.artcraftandroid.capcraft.agent

import java.io.File

/** A project as an assistant names it: the folder's name is its id, never a path. */
internal data class ProjectRef(val id: String, val name: String)

internal fun projectId(path: String): String = File(path).name

/** Finds the project the assistant means by id, or by name when only one has it. */
internal fun resolveProject(query: String, projects: List<ProjectRef>): ProjectRef {
    val wanted = query.trim()
    if (wanted.isEmpty()) throw ToolFailure("\"project\" is required: use an id from list_projects.")
    projects.firstOrNull { it.id == wanted }?.let { return it }
    val named = projects.filter { it.name.equals(wanted, ignoreCase = true) }
    if (named.size == 1) return named[0]
    if (named.size > 1) {
        throw ToolFailure("More than one project is named \"$wanted\". Use one of these ids: " + named.joinToString { it.id })
    }
    throw ToolFailure("No project matches \"$wanted\". Call list_projects to see the ids.")
}
