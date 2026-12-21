package io.github.artcraftandroid.capcraft.agent

import android.content.Context
import android.graphics.Bitmap
import android.os.Build
import android.util.Base64
import android.util.Log
import io.github.artcraftandroid.capcraft.cloud.CloudLink
import io.github.artcraftandroid.capcraft.core.ClipView
import io.github.artcraftandroid.capcraft.core.MobileSession
import io.github.artcraftandroid.capcraft.core.Motion
import io.github.artcraftandroid.capcraft.core.TimelineView
import io.github.artcraftandroid.capcraft.core.createProject
import io.github.artcraftandroid.capcraft.core.duplicateProject
import io.github.artcraftandroid.capcraft.core.engineVersion
import io.github.artcraftandroid.capcraft.core.listProjects as listSavedProjects
import io.github.artcraftandroid.capcraft.core.renameProject
import io.github.artcraftandroid.capcraft.engine.Threads
import io.github.artcraftandroid.capcraft.mcp.McpAccess
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import kotlin.math.max
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/**
 * Everything an assistant can ask Aurora to do. Times are seconds, ids come from `list_projects`
 * and `get_project`. Tools that only read always work; tools that change a project need the
 * user's "Let AI edit projects" switch, and work only while Aurora's editor is closed.
 */
object AgentTools {
    private const val MAX_FADE_SECONDS = 86_400.0
    private const val TAG = "AuroraTools"
    private val HEX_COLOUR = Regex("#[0-9a-fA-F]{6}([0-9a-fA-F]{2})?")

    /** The blend modes the engine reads; "normal" is the empty name on the wire. */
    private val BLEND_MODES = listOf(
        "normal", "multiply", "screen", "add", "lighten", "darken", "overlay", "hardLight", "softLight",
        "colorBurn", "colorDodge", "linearBurn", "difference", "exclusion",
    )

    private const val FRAME_BYTES_SOFT = 110_000
    private const val FRAME_BYTES_HARD = 140_000

    private fun prop(type: String, description: String): JsonObject = buildJsonObject {
        put("type", type)
        put("description", description)
    }

    private fun props(vararg entries: Pair<String, JsonObject>): JsonObject = buildJsonObject {
        for ((key, value) in entries) put(key, value)
    }

    private val PROJECT = prop("string", "The project's id from list_projects. Its name works too when only one project has that name.")
    private val CLIP = prop("string", "A clip id from get_project.")

    val all: List<AgentTool> = listOf(
        AgentTool(
            name = "get_app_info",
            description = "Aurora's version, the engine version, the Android version and whether editing is allowed. " +
                "Call it first to learn what this assistant may do. Read-only.",
            properties = props(),
            run = { app, _ -> appInfo(app) },
        ),
        AgentTool(
            name = "list_projects",
            description = "Lists the video projects saved in Aurora, most recently edited first, with the id every " +
                "other tool takes. Read-only.",
            properties = props("limit" to prop("integer", "How many projects to return, 1 to 50. Omit for 10.")),
            run = { app, a -> listProjectsTool(app, a) },
        ),
        AgentTool(
            name = "get_project",
            description = "Shows a project's timeline: canvas size, length, and every track with its clips (id, kind, " +
                "start and length in seconds, speed, volume, text, effects). Read-only. Not available while the " +
                "editor is open.",
            properties = props("project" to PROJECT),
            required = listOf("project"),
            run = { app, a -> getProject(app, a) },
        ),
        AgentTool(
            name = "get_frame",
            description = "Returns one picture of the project at a moment in time, so you can look at the video. " +
                "Read-only. Not available while the editor is open.",
            properties = props(
                "project" to PROJECT,
                "time_seconds" to prop("number", "Where on the timeline, in seconds. Omit for the start."),
                "max_size" to prop("integer", "The longest side of the picture in pixels, 160 to 1024. Omit for 480."),
            ),
            required = listOf("project"),
            run = { app, a -> getFrame(app, a) },
        ),
        AgentTool(
            name = "get_logs",
            description = "Reads the end of Aurora's own log, with private paths and credentials removed. Use it to find " +
                "out why something failed. Read-only.",
            properties = props(
                "lines" to prop("integer", "How many of the last lines to return, 1 to 500. Omit for 100."),
                "crash" to prop("boolean", "True for the newest crash report instead of the normal log."),
            ),
            run = { app, a -> getLogs(app, a) },
        ),
        AgentTool(
            name = "list_backups",
            description = "Lists the automatic backups of a project, newest first. One is made before an assistant's " +
                "first change in each session. Read-only.",
            properties = props("project" to PROJECT),
            required = listOf("project"),
            run = { app, a -> listBackups(app, a) },
        ),
        AgentTool(
            name = "create_project",
            description = "Makes a new, empty project. Needs editing to be allowed.",
            properties = props(
                "name" to prop("string", "The project's title, 1 to 80 characters."),
                "width" to prop("integer", "Canvas width in pixels, 144 to 4096. Omit for 1080."),
                "height" to prop("integer", "Canvas height in pixels, 144 to 4096. Omit for 1920."),
                "fps" to prop("integer", "Frames per second, 1 to 120. Omit for 30."),
            ),
            required = listOf("name"),
            edits = true,
            run = { app, a -> createProjectTool(app, a) },
        ),
        AgentTool(
            name = "rename_project",
            description = "Gives a project a new title. Needs editing to be allowed.",
            properties = props("project" to PROJECT, "name" to prop("string", "The new title, 1 to 80 characters.")),
            required = listOf("project", "name"),
            edits = true,
            run = { app, a -> renameProjectTool(app, a) },
        ),
        AgentTool(
            name = "duplicate_project",
            description = "Copies a whole project, media included. Do this before a big change you may want to undo. " +
                "Needs editing to be allowed.",
            properties = props("project" to PROJECT, "name" to prop("string", "The copy's title. Omit to add \"copy\".")),
            required = listOf("project"),
            edits = true,
            run = { app, a -> duplicateProjectTool(app, a) },
        ),
        AgentTool(
            name = "add_text",
            description = "Adds a text clip, on top of the video, with Aurora's default look. Returns the new clip's id. " +
                "Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "text" to prop("string", "The words, 1 to 500 characters."),
                "start_seconds" to prop("number", "Where on the timeline it appears."),
                "duration_seconds" to prop("number", "How long it stays, 0.1 to 3600."),
            ),
            required = listOf("project", "text", "start_seconds", "duration_seconds"),
            edits = true,
            run = { app, a -> addText(app, a) },
        ),
        AgentTool(
            name = "split_clip",
            description = "Cuts a clip in two at a point on the timeline. The point must fall inside the clip. " +
                "Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clip" to CLIP,
                "at_seconds" to prop("number", "The timeline time to cut at, in seconds."),
            ),
            required = listOf("project", "clip", "at_seconds"),
            edits = true,
            run = { app, a ->
                val clip = a.text("clip")
                val at = toMicros(a.number("at_seconds"), "at_seconds")
                edit(app, a) { split(listOf(clip), at) }
            },
        ),
        AgentTool(
            name = "trim_clip",
            description = "Shortens a clip by taking time off its start, its end, or both. Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clip" to CLIP,
                "from_start_seconds" to prop("number", "Seconds to remove from the start. Omit or 0 for none."),
                "from_end_seconds" to prop("number", "Seconds to remove from the end. Omit or 0 for none."),
            ),
            required = listOf("project", "clip"),
            edits = true,
            run = { app, a -> trimClip(app, a) },
        ),
        AgentTool(
            name = "delete_clips",
            description = "Removes clips from the timeline. Undo or restore_backup can bring them back. " +
                "Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clips" to buildJsonObject {
                    put("type", "array")
                    put("description", "The ids of the clips to remove, 1 to 50.")
                    put("items", prop("string", "A clip id from get_project."))
                },
            ),
            required = listOf("project", "clips"),
            edits = true,
            run = { app, a ->
                val clips = a.texts("clips")
                if (clips.isEmpty() || clips.size > 50) throw ToolFailure("\"clips\" must hold 1 to 50 ids.")
                edit(app, a) { delete(clips) }
            },
        ),
        AgentTool(
            name = "cut_range",
            description = "Takes a stretch of time out of the timeline and closes the gap. Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "start_seconds" to prop("number", "Where the cut starts, in seconds."),
                "end_seconds" to prop("number", "Where the cut ends, in seconds. Must be after the start."),
            ),
            required = listOf("project", "start_seconds", "end_seconds"),
            edits = true,
            run = { app, a ->
                val start = toMicros(a.number("start_seconds"), "start_seconds")
                val end = toMicros(a.number("end_seconds"), "end_seconds")
                if (end <= start) throw ToolFailure("\"end_seconds\" must be after \"start_seconds\".")
                edit(app, a) { cutRange(start, end) }
            },
        ),
        AgentTool(
            name = "reorder_clip",
            description = "Moves a clip on the main video track to another place in the order. Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clip" to CLIP,
                "position" to prop("integer", "Its new place, counting from 0 for the first clip."),
            ),
            required = listOf("project", "clip", "position"),
            edits = true,
            run = { app, a ->
                val clip = a.text("clip")
                val position = a.optInt("position") ?: throw ToolFailure("\"position\" is required.")
                if (position < 0) throw ToolFailure("\"position\" cannot be negative.")
                edit(app, a) { reorderMain(clip, position.toUInt()) }
            },
        ),
        AgentTool(
            name = "duplicate_clip",
            description = "Copies a clip. Returns the copy's id. Needs editing to be allowed.",
            properties = props("project" to PROJECT, "clip" to CLIP),
            required = listOf("project", "clip"),
            edits = true,
            run = { app, a ->
                val clip = a.text("clip")
                edit(app, a) { duplicate(clip) }
            },
        ),
        AgentTool(
            name = "set_clip_speed",
            description = "Plays a clip faster or slower. 1 is normal speed. Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clip" to CLIP,
                "speed" to prop("number", "The speed, 0.1 to 8. 2 is twice as fast, 0.5 is half."),
            ),
            required = listOf("project", "clip", "speed"),
            edits = true,
            run = { app, a ->
                val clip = a.text("clip")
                val speed = a.number("speed")
                if (speed < 0.1 || speed > 8.0) throw ToolFailure("\"speed\" must be between 0.1 and 8.")
                edit(app, a) {
                    applyBatch(
                        buildJsonArray {
                            add(
                                buildJsonObject {
                                    put("op", "setClipSpeed")
                                    put("clipId", clip)
                                    put("speed", speed)
                                },
                            )
                        }.toString(),
                    )
                }
            },
        ),
        AgentTool(
            name = "set_clip_audio",
            description = "Sets a clip's volume, mutes it, or sets its fade in and fade out. Give at least one. " +
                "Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clip" to CLIP,
                "volume" to prop("number", "Loudness, 0 (silent) to 4. 1 is the original."),
                "muted" to prop("boolean", "True to switch the clip's own sound off, false to switch it on."),
                "fade_in_seconds" to prop("number", "Seconds of fade in at the start."),
                "fade_out_seconds" to prop("number", "Seconds of fade out at the end."),
            ),
            required = listOf("project", "clip"),
            edits = true,
            run = { app, a -> setClipAudio(app, a) },
        ),
        AgentTool(
            name = "set_clip_look",
            description = "Sets how a clip looks on the picture: its opacity, mirroring left to right or top to bottom, " +
                "and its blend mode. Give at least one. Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clip" to CLIP,
                "opacity" to prop("number", "How solid the clip is, 0 (invisible) to 1 (solid). 1 is the original."),
                "flip_h" to prop("boolean", "True to mirror the clip left to right, false to undo it."),
                "flip_v" to prop("boolean", "True to mirror the clip top to bottom, false to undo it."),
                "blend" to prop(
                    "string",
                    "How the clip mixes with what is beneath it: " + BLEND_MODES.joinToString(", ") + ". \"normal\" is the default.",
                ),
            ),
            required = listOf("project", "clip"),
            edits = true,
            run = { app, a -> setClipLook(app, a) },
        ),
        AgentTool(
            name = "set_clip_crop",
            description = "Trims the edges of a clip's picture: how much to take off the left, top, right and bottom, " +
                "as fractions from 0 to 0.9. Left and right together, and top and bottom together, may take off at most 0.9. " +
                "An edge left out counts as 0, so this replaces the whole crop; all four at 0 takes the crop off. Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clip" to CLIP,
                "left" to prop("number", "Off the left edge, 0 to 0.9. 0 keeps it."),
                "top" to prop("number", "Off the top edge, 0 to 0.9. 0 keeps it."),
                "right" to prop("number", "Off the right edge, 0 to 0.9. 0 keeps it."),
                "bottom" to prop("number", "Off the bottom edge, 0 to 0.9. 0 keeps it."),
            ),
            required = listOf("project", "clip"),
            edits = true,
            run = { app, a -> setClipCrop(app, a) },
        ),
        AgentTool(
            name = "set_clip_transform",
            description = "Sets where and how big a clip sits on the picture: its scale (1 is the original size, " +
                "above 1 zooms in so a clip can fill the frame), its offset from the centre, and its rotation in degrees. " +
                "Give at least one. Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clip" to CLIP,
                "scale" to prop("number", "Size, 0.05 to 8. 1 is the original; 1.5 is one and a half times larger."),
                "offset_x" to prop("number", "Move across, -3 to 3 in frame widths. 0 is the centre; positive moves right."),
                "offset_y" to prop("number", "Move down, -3 to 3 in frame heights. 0 is the centre; positive moves down."),
                "rotation" to prop("number", "Turn in degrees, -360 to 360. The clip keeps it between -180 and 180, so 370 becomes 10. 0 is upright."),
            ),
            required = listOf("project", "clip"),
            edits = true,
            run = { app, a -> setClipTransform(app, a) },
        ),
        AgentTool(
            name = "set_text_style",
            description = "Changes a text clip's look: its size, colour, bold, italic, underline or alignment. " +
                "Give at least one. The rest of its style is kept. Needs editing to be allowed.",
            properties = props(
                "project" to PROJECT,
                "clip" to CLIP,
                "font_size" to prop("number", "Text height as a percent of the frame height, 1 to 100. Aurora's default is 9."),
                "color" to prop("string", "Colour as #rrggbb, for example #ffffff."),
                "bold" to prop("boolean", "True for bold, false for regular weight."),
                "italic" to prop("boolean", "True to slant the text, false to straighten it."),
                "underline" to prop("boolean", "True to underline the text, false to remove the underline."),
                "align" to prop("string", "left, center or right."),
            ),
            required = listOf("project", "clip"),
            edits = true,
            run = { app, a -> setTextStyle(app, a) },
        ),
        AgentTool(
            name = "undo",
            description = "Undoes the last change. History is kept only while the assistant's session for the project is " +
                "open, about two minutes after the last change. After that use restore_backup. Needs editing to be allowed.",
            properties = props("project" to PROJECT),
            required = listOf("project"),
            edits = true,
            run = { app, a ->
                edit(app, a) {
                    if (!view().canUndo) throw ToolFailure("There is nothing to undo in this session. Try list_backups and restore_backup.")
                    undo()
                }
            },
        ),
        AgentTool(
            name = "redo",
            description = "Redoes what undo took back. Needs editing to be allowed.",
            properties = props("project" to PROJECT),
            required = listOf("project"),
            edits = true,
            run = { app, a ->
                edit(app, a) {
                    if (!view().canRedo) throw ToolFailure("There is nothing to redo in this session.")
                    redo()
                }
            },
        ),
        AgentTool(
            name = "restore_backup",
            description = "Puts a backup from list_backups back as the project. The project as it is now is backed up first, " +
                "so this can itself be reversed. Needs editing to be allowed.",
            properties = props("project" to PROJECT, "backup" to prop("string", "A backup name from list_backups.")),
            required = listOf("project", "backup"),
            edits = true,
            run = { app, a -> restoreBackup(app, a) },
        ),
    )

    private val byName = all.associateBy { it.name }

    /** Runs a tool by name, turning every failure into an answer the assistant can read. */
    suspend fun call(app: Context, name: String, arguments: JsonObject): ToolResult {
        val tool = byName[name] ?: return ToolResult.error("Aurora has no tool called \"$name\".")
        if (tool.edits && !AgentPermissions.canEdit(app)) {
            return ToolResult.error(
                "Editing is switched off. Ask the user to turn on \"Let AI edit projects\" in Aurora's Me > Settings.",
            )
        }
        return try {
            tool.run(app, Args(arguments))
        } catch (e: CancellationException) {
            throw e
        } catch (e: ToolFailure) {
            ToolResult.error(e.message ?: "Aurora could not do that.")
        } catch (e: Exception) {
            Log.w(TAG, "The tool $name failed", e)
            ToolResult.error("Aurora could not do that.")
        }
    }

    // ---- reading

    private suspend fun appInfo(app: Context): ToolResult {
        HeadlessEditor.ready(app)
        val info = app.packageManager.getPackageInfo(app.packageName, 0)
        return ToolResult.json(
            buildJsonObject {
                put("app", info.versionName ?: "")
                put("versionCode", info.longVersionCode)
                put("engine", engineVersion())
                put("android", Build.VERSION.SDK_INT)
                put("device", Build.MANUFACTURER + " " + Build.MODEL)
                put("editorOpen", HeadlessEditor.editorIsOpen())
                put("editingAllowed", AgentPermissions.canEdit(app))
                put("usbServer", McpAccess.isOn(app))
                put("cloudLink", CloudLink.status.value.name.lowercase())
            },
        )
    }

    private suspend fun listProjectsTool(app: Context, a: Args): ToolResult {
        HeadlessEditor.ready(app)
        val limit = (a.optInt("limit") ?: 0).let { if (it <= 0) 10 else it.coerceAtMost(50) }
        val projects = withContext(Threads.commands) { listSavedProjects() }.take(limit)
        return ToolResult.json(
            buildJsonArray {
                for (project in projects) {
                    add(
                        buildJsonObject {
                            put("id", projectId(project.path))
                            put("name", project.name)
                            put("durationSeconds", toSeconds(project.durationUs))
                            put("width", project.width.toInt())
                            put("height", project.height.toInt())
                            put("modifiedMs", project.modifiedMs)
                        },
                    )
                }
            },
        )
    }

    private suspend fun getProject(app: Context, a: Args): ToolResult {
        val found = findProject(app, a.text("project"))
        val view = HeadlessEditor.run(app, found.path, mutates = false) { it.view() }
        return ToolResult.json(timelineJson(found.id, view))
    }

    private suspend fun getFrame(app: Context, a: Args): ToolResult {
        val found = findProject(app, a.text("project"))
        val longest = (a.optInt("max_size") ?: 480).coerceIn(160, 1024)
        val asked = a.optNumber("time_seconds") ?: 0.0
        val shot = HeadlessEditor.run(app, found.path, mutates = false) { session ->
            val view = session.view()
            val at = toMicros(asked.coerceAtLeast(0.0), "time_seconds").coerceAtMost(max(view.durationUs - 1, 0L))
            val side = max(view.width.toInt(), view.height.toInt()).coerceAtLeast(2)
            val scale = longest.toDouble() / side
            val width = max(2, (view.width.toInt() * scale).roundToInt())
            val height = max(2, (view.height.toInt() * scale).roundToInt())
            val picture = session.frame(at, width.toUInt(), height.toUInt(), Motion.STILL)
            Triple(at, picture.width.toInt() to picture.height.toInt(), encodeJpeg(picture.rgba, picture.width.toInt(), picture.height.toInt()))
        }
        val (at, size, jpeg) = shot
        val caption = "Frame at " + toSeconds(at) + " s of " + found.name + ", " + size.first + "x" + size.second + "."
        return ToolResult(
            listOf(
                ToolPart.Image(Base64.encodeToString(jpeg, Base64.NO_WRAP), "image/jpeg"),
                ToolPart.Text(caption),
            ),
        )
    }

    /** A JPEG of the picture, lowering quality until it is small enough to send. */
    private fun encodeJpeg(rgba: ByteArray, width: Int, height: Int): ByteArray {
        if (width <= 0 || height <= 0 || rgba.size < width * height * 4) throw ToolFailure("Aurora could not draw that frame.")
        val bitmap = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        try {
            bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(rgba))
            var quality = 80
            while (true) {
                val out = ByteArrayOutputStream()
                bitmap.compress(Bitmap.CompressFormat.JPEG, quality, out)
                val bytes = out.toByteArray()
                if (bytes.size <= FRAME_BYTES_SOFT || quality <= 35) {
                    if (bytes.size > FRAME_BYTES_HARD) throw ToolFailure("The picture is too detailed to send. Ask again with a smaller max_size.")
                    return bytes
                }
                quality -= 15
            }
        } finally {
            bitmap.recycle()
        }
    }

    private fun getLogs(app: Context, a: Args): ToolResult {
        val lines = a.optInt("lines") ?: 100
        val crash = a.optBool("crash") ?: false
        return ToolResult.text(LogReader.read(File(app.filesDir, "engine/logs"), crash, lines))
    }

    private suspend fun listBackups(app: Context, a: Args): ToolResult {
        val found = findProject(app, a.text("project"))
        val names = withContext(Threads.commands) { Backups.list(File(found.path)) }
        return ToolResult.json(buildJsonArray { names.forEach { add(kotlinx.serialization.json.JsonPrimitive(it)) } })
    }

    // ---- changing

    private suspend fun createProjectTool(app: Context, a: Args): ToolResult {
        val name = a.text("name").trim()
        if (name.isEmpty() || name.length > 80) throw ToolFailure("\"name\" must be 1 to 80 characters.")
        val width = a.optInt("width") ?: 1080
        val height = a.optInt("height") ?: 1920
        val fps = a.optInt("fps") ?: 30
        if (width !in 144..4096 || height !in 144..4096) throw ToolFailure("\"width\" and \"height\" must be 144 to 4096.")
        if (fps !in 1..120) throw ToolFailure("\"fps\" must be 1 to 120.")
        HeadlessEditor.ready(app)
        val made = withContext(Threads.commands) { createProject(name, width.toUInt(), height.toUInt(), fps.toUInt()) }
        return ToolResult.json(
            buildJsonObject {
                put("ok", true)
                put("project", projectId(made.path))
                put("name", made.name)
            },
        )
    }

    private suspend fun renameProjectTool(app: Context, a: Args): ToolResult {
        val name = a.text("name").trim()
        if (name.isEmpty() || name.length > 80) throw ToolFailure("\"name\" must be 1 to 80 characters.")
        val found = findProject(app, a.text("project"))
        val renamed = HeadlessEditor.exclusive(app, found.path) { renameProject(found.path, name) }
        return ToolResult.json(
            buildJsonObject {
                put("ok", true)
                put("project", found.id)
                put("name", renamed.name)
            },
        )
    }

    private suspend fun duplicateProjectTool(app: Context, a: Args): ToolResult {
        val found = findProject(app, a.text("project"))
        val title = (a.optText("name") ?: (found.name + " copy")).trim().take(80)
        if (title.isEmpty()) throw ToolFailure("\"name\" cannot be empty.")
        val copy = HeadlessEditor.exclusive(app, found.path) { duplicateProject(found.path, title) }
        return ToolResult.json(
            buildJsonObject {
                put("ok", true)
                put("project", projectId(copy.path))
                put("name", copy.name)
            },
        )
    }

    private suspend fun addText(app: Context, a: Args): ToolResult {
        val words = a.text("text")
        if (words.isBlank() || words.length > 500) throw ToolFailure("\"text\" must be 1 to 500 characters.")
        val start = toMicros(a.number("start_seconds"), "start_seconds")
        val duration = a.number("duration_seconds")
        if (duration < 0.1 || duration > 3600.0) throw ToolFailure("\"duration_seconds\" must be 0.1 to 3600.")
        val length = toMicros(duration, "duration_seconds")
        val style = buildJsonObject { put("content", words) }.toString()
        return edit(app, a) { addText(start, length, style) }
    }

    private suspend fun trimClip(app: Context, a: Args): ToolResult {
        val clip = a.text("clip")
        val fromStart = a.optNumber("from_start_seconds") ?: 0.0
        val fromEnd = a.optNumber("from_end_seconds") ?: 0.0
        if (fromStart < 0.0 || fromEnd < 0.0) throw ToolFailure("The seconds to remove cannot be negative.")
        if (fromStart == 0.0 && fromEnd == 0.0) throw ToolFailure("Give from_start_seconds, from_end_seconds, or both.")
        val head = toMicros(fromStart, "from_start_seconds")
        val tail = toMicros(fromEnd, "from_end_seconds")
        return edit(app, a) {
            var latest = view()
            if (head > 0L) latest = trim(clip, true, head)
            if (tail > 0L) latest = trim(clip, false, -tail)
            latest
        }
    }

    private suspend fun setClipAudio(app: Context, a: Args): ToolResult {
        val clip = a.text("clip")
        val volume = a.optNumber("volume")
        val muted = a.optBool("muted")
        val fadeIn = a.optNumber("fade_in_seconds")
        val fadeOut = a.optNumber("fade_out_seconds")
        if (volume == null && muted == null && fadeIn == null && fadeOut == null) {
            throw ToolFailure("Give at least one of volume, muted, fade_in_seconds, fade_out_seconds.")
        }
        if (volume != null && (volume < 0.0 || volume > 4.0)) throw ToolFailure("\"volume\" must be between 0 and 4.")
        if ((fadeIn != null && fadeIn < 0.0) || (fadeOut != null && fadeOut < 0.0)) throw ToolFailure("Fades cannot be negative.")
        // A fade longer than a day is not a fade; a huge number would also reach the engine unchecked.
        if ((fadeIn != null && fadeIn > MAX_FADE_SECONDS) || (fadeOut != null && fadeOut > MAX_FADE_SECONDS)) {
            throw ToolFailure("Fades can be at most $MAX_FADE_SECONDS seconds.")
        }
        val patch = buildJsonObject {
            if (volume != null) put("volume", volume)
            if (muted != null) put("muted", muted)
            if (fadeIn != null) put("fadeIn", fadeIn)
            if (fadeOut != null) put("fadeOut", fadeOut)
        }
        return edit(app, a) {
            applyBatch(
                buildJsonArray {
                    add(
                        buildJsonObject {
                            put("op", "updateClip")
                            put("clipId", clip)
                            put("patch", patch)
                        },
                    )
                }.toString(),
            )
        }
    }

    private suspend fun setClipLook(app: Context, a: Args): ToolResult {
        val clip = a.text("clip")
        val opacity = a.optNumber("opacity")
        val flipH = a.optBool("flip_h")
        val flipV = a.optBool("flip_v")
        val blend = a.optText("blend")
        if (opacity == null && flipH == null && flipV == null && blend == null) {
            throw ToolFailure("Give at least one of opacity, flip_h, flip_v, blend.")
        }
        if (opacity != null && (opacity.isNaN() || opacity < 0.0 || opacity > 1.0)) {
            throw ToolFailure("\"opacity\" must be between 0 and 1.")
        }
        if (blend != null && blend !in BLEND_MODES) {
            throw ToolFailure("\"blend\" must be one of: " + BLEND_MODES.joinToString(", ") + ".")
        }
        val patch = buildJsonObject {
            if (opacity != null) put("opacity", opacity)
            if (flipH != null) put("flipH", flipH)
            if (flipV != null) put("flipV", flipV)
            if (blend != null) put("blend", if (blend == "normal") "" else blend)
        }
        return edit(app, a) {
            applyBatch(
                buildJsonArray {
                    add(
                        buildJsonObject {
                            put("op", "updateClip")
                            put("clipId", clip)
                            put("patch", patch)
                        },
                    )
                }.toString(),
            )
        }
    }

    /** The properties that have keyframes on a clip, by wire name: a key overrides the constant on screen. */
    private fun keyedNames(json: String): Set<String> = runCatching {
        val keys = org.json.JSONObject(json).optJSONArray("keys") ?: return@runCatching emptySet<String>()
        (0 until keys.length()).mapNotNull { keys.optJSONObject(it)?.optString("property")?.takeIf { name -> name.isNotEmpty() } }.toSet()
    }.getOrDefault(emptySet())

    private suspend fun setClipCrop(app: Context, a: Args): ToolResult {
        val clip = a.text("clip")
        val left = a.optNumber("left") ?: 0.0
        val top = a.optNumber("top") ?: 0.0
        val right = a.optNumber("right") ?: 0.0
        val bottom = a.optNumber("bottom") ?: 0.0
        for ((name, value) in listOf("left" to left, "top" to top, "right" to right, "bottom" to bottom)) {
            if (value.isNaN() || value < 0.0 || value > 0.9) {
                throw ToolFailure("\"$name\" must be between 0 and 0.9, as a fraction of the picture. 0 keeps that edge.")
            }
        }
        // Refused rather than trimmed: the engine would quietly pull the numbers back otherwise.
        // The tiny margin keeps 0.45 + 0.45 from failing on floating-point rounding.
        val limit = 0.9 + 1e-9
        if (left + right > limit || top + bottom > limit) {
            throw ToolFailure("Left and right together, and top and bottom together, can take off at most 0.9 of the picture.")
        }
        // All four at 0 takes the crop off.
        val cut = left > 0.0 || top > 0.0 || right > 0.0 || bottom > 0.0
        val crop: JsonElement = if (cut) {
            buildJsonObject {
                put("left", left)
                put("top", top)
                put("right", right)
                put("bottom", bottom)
            }
        } else {
            JsonNull
        }
        val patch = buildJsonObject { put("crop", crop) }
        return edit(app, a) {
            // A missing clip would otherwise answer ok with nothing changed.
            view().rows.asSequence().flatMap { it.clips.asSequence() }.firstOrNull { it.id == clip }
                ?: throw ToolFailure("There is no clip \"$clip\" in this project.")
            applyBatch(
                buildJsonArray {
                    add(
                        buildJsonObject {
                            put("op", "updateClip")
                            put("clipId", clip)
                            put("patch", patch)
                        },
                    )
                }.toString(),
            )
        }
    }

    private suspend fun setClipTransform(app: Context, a: Args): ToolResult {
        val clip = a.text("clip")
        val scale = a.optNumber("scale")
        val offsetX = a.optNumber("offset_x")
        val offsetY = a.optNumber("offset_y")
        val rotation = a.optNumber("rotation")
        if (scale == null && offsetX == null && offsetY == null && rotation == null) {
            throw ToolFailure("Give at least one of scale, offset_x, offset_y, rotation.")
        }
        if (scale != null && (scale.isNaN() || scale < 0.05 || scale > 8.0)) {
            throw ToolFailure("\"scale\" must be between 0.05 and 8. 1 is the original size.")
        }
        if (offsetX != null && (offsetX.isNaN() || offsetX < -3.0 || offsetX > 3.0)) {
            throw ToolFailure("\"offset_x\" must be between -3 and 3, in frame widths. 0 is the centre.")
        }
        if (offsetY != null && (offsetY.isNaN() || offsetY < -3.0 || offsetY > 3.0)) {
            throw ToolFailure("\"offset_y\" must be between -3 and 3, in frame heights. 0 is the centre.")
        }
        if (rotation != null && (rotation.isNaN() || rotation < -360.0 || rotation > 360.0)) {
            throw ToolFailure("\"rotation\" must be between -360 and 360 degrees.")
        }
        val patch = buildJsonObject {
            if (scale != null) put("scale", scale)
            if (offsetX != null) put("offsetX", offsetX)
            if (offsetY != null) put("offsetY", offsetY)
            if (rotation != null) put("rotation", rotation)
        }
        return edit(app, a) {
            val target = view().rows.asSequence().flatMap { it.clips.asSequence() }.firstOrNull { it.id == clip }
                ?: throw ToolFailure("There is no clip \"$clip\" in this project.")
            // A keyframe on the same property overrides the constant, so the change would not show.
            val keyed = keyedNames(target.json)
            for ((property, value) in listOf("scale" to scale, "offsetX" to offsetX, "offsetY" to offsetY, "rotation" to rotation)) {
                if (value != null && property in keyed) {
                    throw ToolFailure("This clip has keyframes on $property, and they override the constant. Open the clip in Aurora to change its keys.")
                }
            }
            applyBatch(
                buildJsonArray {
                    add(
                        buildJsonObject {
                            put("op", "updateClip")
                            put("clipId", clip)
                            put("patch", patch)
                        },
                    )
                }.toString(),
            )
        }
    }

    private suspend fun setTextStyle(app: Context, a: Args): ToolResult {
        val clip = a.text("clip")
        val size = a.optNumber("font_size")
        val color = a.optText("color")
        val bold = a.optBool("bold")
        val italic = a.optBool("italic")
        val underline = a.optBool("underline")
        val align = a.optText("align")
        if (size == null && color == null && bold == null && italic == null && underline == null && align == null) {
            throw ToolFailure("Give at least one of font_size, color, bold, italic, underline, align.")
        }
        if (size != null && (size.isNaN() || size < 1.0 || size > 100.0)) {
            throw ToolFailure("\"font_size\" must be between 1 and 100, as a percent of the frame height. Aurora's default is 9.")
        }
        if (color != null && !HEX_COLOUR.matches(color)) throw ToolFailure("\"color\" must look like #rrggbb.")
        if (align != null && align !in listOf("left", "center", "right")) throw ToolFailure("\"align\" must be left, center or right.")
        return edit(app, a) {
            val target = view().rows.asSequence().flatMap { it.clips.asSequence() }.firstOrNull { it.id == clip }
                ?: throw ToolFailure("There is no clip \"$clip\" in this project.")
            // The whole style goes back in one piece: a patch with only some fields would reset the rest.
            val style = runCatching { org.json.JSONObject(target.json).optJSONObject("text") }.getOrNull()
                ?: throw ToolFailure("\"$clip\" is not a text clip.")
            // The engine keeps the cap height as a fraction of the frame height: 9 percent is 0.09.
            if (size != null) style.put("fontSize", size / 100.0)
            if (color != null) style.put("color", color)
            if (bold != null) style.put("fontWeight", if (bold) 700.0 else 400.0)
            if (italic != null) style.put("italic", italic)
            if (underline != null) style.put("underline", underline)
            if (align != null) style.put("align", align)
            val command = org.json.JSONArray().put(
                org.json.JSONObject()
                    .put("op", "updateClip")
                    .put("clipId", clip)
                    .put("patch", org.json.JSONObject().put("text", style)),
            )
            applyBatch(command.toString())
        }
    }

    private suspend fun restoreBackup(app: Context, a: Args): ToolResult {
        val backup = a.text("backup")
        val found = findProject(app, a.text("project"))
        HeadlessEditor.exclusive(app, found.path) {
            val folder = File(found.path)
            // Refuse a name that is not there before anything is copied or pruned: a bad name
            // must not push the oldest backups out of the folder.
            if (!Backups.has(folder, backup)) throw ToolFailure("There is no backup called \"$backup\". Call list_backups.")
            Backups.snapshot(folder)
            if (!Backups.restore(folder, backup)) throw ToolFailure("The backup \"$backup\" could not be restored.")
        }
        return ToolResult.json(
            buildJsonObject {
                put("ok", true)
                put("project", found.id)
                put("restored", backup)
            },
        )
    }

    // ---- shared

    private class Found(val id: String, val name: String, val path: String)

    private suspend fun findProject(app: Context, query: String): Found {
        HeadlessEditor.ready(app)
        val projects = withContext(Threads.commands) { listSavedProjects() }
        val ref = resolveProject(query, projects.map { ProjectRef(projectId(it.path), it.name) })
        val summary = projects.first { projectId(it.path) == ref.id }
        return Found(ref.id, summary.name, summary.path)
    }

    /** Runs a change on the project the arguments name and answers with a short summary of the result. */
    private suspend fun edit(app: Context, a: Args, change: MobileSession.() -> TimelineView): ToolResult {
        val found = findProject(app, a.text("project"))
        val view = HeadlessEditor.run(app, found.path, mutates = true) { it.change() }
        return ToolResult.json(
            buildJsonObject {
                put("ok", true)
                put("project", found.id)
                if (view.createdId.isNotEmpty()) put("createdId", view.createdId)
                put("durationSeconds", toSeconds(view.durationUs))
                put("clipCount", view.rows.sumOf { it.clips.size })
                put("canUndo", view.canUndo)
                put("canRedo", view.canRedo)
            },
        )
    }

    private fun timelineJson(id: String, view: TimelineView): JsonObject {
        var budget = 200
        var cut = false
        return buildJsonObject {
            put("project", id)
            put("name", view.name)
            put("width", view.width.toInt())
            put("height", view.height.toInt())
            put("fps", if (view.fpsDen == 0L) 0.0 else Math.round(view.fpsNum * 100.0 / view.fpsDen) / 100.0)
            put("durationSeconds", toSeconds(view.durationUs))
            put("canUndo", view.canUndo)
            put("canRedo", view.canRedo)
            put(
                "rows",
                buildJsonArray {
                    for (row in view.rows) {
                        add(
                            buildJsonObject {
                                put("track", row.trackId)
                                put("kind", row.kind.name.lowercase())
                                if (row.muted) put("muted", true)
                                if (!row.visible) put("hidden", true)
                                put(
                                    "clips",
                                    buildJsonArray {
                                        for (clip in row.clips) {
                                            if (budget <= 0) {
                                                cut = true
                                                break
                                            }
                                            budget -= 1
                                            add(clipJson(clip))
                                        }
                                    },
                                )
                            },
                        )
                    }
                },
            )
            if (cut) put("truncated", true)
        }
    }

    private fun clipJson(clip: ClipView): JsonObject = buildJsonObject {
        put("id", clip.id)
        put("kind", clip.kind)
        if (clip.name.isNotEmpty()) put("name", clip.name)
        put("startSeconds", toSeconds(clip.startUs))
        put("durationSeconds", toSeconds(clip.durationUs))
        if (clip.sourceStartUs != 0L) put("sourceStartSeconds", toSeconds(clip.sourceStartUs))
        if (clip.speed != 1.0) put("speed", clip.speed)
        if (clip.volume != 1.0) put("volume", clip.volume)
        if (clip.muted) put("muted", true)
        if (clip.fadeInUs > 0L) put("fadeInSeconds", toSeconds(clip.fadeInUs))
        if (clip.fadeOutUs > 0L) put("fadeOutSeconds", toSeconds(clip.fadeOutUs))
        if (clip.text.isNotEmpty()) put("text", clip.text.take(300))
        if (clip.effectId.isNotEmpty()) put("effect", clip.effectId)
        if (clip.transitionId.isNotEmpty()) {
            put("transition", clip.transitionId)
            put("transitionSeconds", toSeconds(clip.transitionUs))
        }
        lookJson(clip)?.let { put("look", it) }
    }

    /** How the clip looks on the picture, read from the clip's own document: opacity, mirroring, blend and, for text, its style. */
    private fun lookJson(clip: ClipView): JsonObject? = runCatching {
        val node = org.json.JSONObject(clip.json)
        buildJsonObject {
            val opacity = node.optDouble("opacity", 1.0)
            if (opacity != 1.0) put("opacity", opacity)
            if (node.optBoolean("flipH")) put("flipH", true)
            if (node.optBoolean("flipV")) put("flipV", true)
            val blend = node.optString("blend", "")
            if (blend.isNotEmpty()) put("blend", blend)
            node.optJSONObject("text")?.let { t ->
                put(
                    "textStyle",
                    buildJsonObject {
                        put("fontSize", t.optDouble("fontSize").takeIf { it.isFinite() }?.times(100.0))
                        put("fontWeight", t.optDouble("fontWeight"))
                        put("color", t.optString("color"))
                        put("align", t.optString("align"))
                        put("italic", t.optBoolean("italic"))
                        put("underline", t.optBoolean("underline"))
                    },
                )
            }
        }.takeIf { it.isNotEmpty() }
    }.getOrNull()
}
