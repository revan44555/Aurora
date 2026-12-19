package io.github.artcraftandroid.capcraft.agent

import android.content.Context
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** One thing an assistant can ask Aurora to do. The same list serves the USB server and the cloud link. */
class AgentTool(
    val name: String,
    val description: String,
    /** The JSON Schema `properties` of the arguments. */
    val properties: JsonObject,
    val required: List<String> = emptyList(),
    /** True for tools that change a project: they need "Let AI edit projects" to be on. */
    val edits: Boolean = false,
    val run: suspend (Context, Args) -> ToolResult,
) {
    /** The tool as MCP lists it: name, description, input schema and hints. */
    fun listing(): JsonObject = buildJsonObject {
        put("name", name)
        put("description", description)
        put(
            "inputSchema",
            buildJsonObject {
                put("type", "object")
                put("properties", properties)
                if (required.isNotEmpty()) put("required", buildJsonArray { required.forEach { add(JsonPrimitive(it)) } })
            },
        )
        put(
            "annotations",
            buildJsonObject {
                put("readOnlyHint", !edits)
                put("openWorldHint", false)
            },
        )
    }
}
