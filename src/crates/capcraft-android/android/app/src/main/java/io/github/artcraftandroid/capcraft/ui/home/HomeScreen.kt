package io.github.artcraftandroid.capcraft.ui.home

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.graphics.SurfaceTexture
import android.graphics.drawable.AnimatedImageDrawable
import android.graphics.drawable.Drawable
import android.media.MediaPlayer
import android.net.Uri
import android.content.Intent
import android.view.Surface
import android.view.TextureView
import android.widget.ImageView
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.core.content.FileProvider
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import io.github.artcraftandroid.capcraft.R
import io.github.artcraftandroid.capcraft.agent.AgentPermissions
import io.github.artcraftandroid.capcraft.appfunctions.AgentAccess
import io.github.artcraftandroid.capcraft.cloud.CloudLink
import io.github.artcraftandroid.capcraft.cloud.CloudStatus
import io.github.artcraftandroid.capcraft.mcp.McpAccess
import io.github.artcraftandroid.capcraft.core.ProjectSummary
import io.github.artcraftandroid.capcraft.core.createProject
import io.github.artcraftandroid.capcraft.core.deleteProject
import io.github.artcraftandroid.capcraft.core.listTrash
import io.github.artcraftandroid.capcraft.core.restoreProject
import io.github.artcraftandroid.capcraft.core.trashProject
import io.github.artcraftandroid.capcraft.core.duplicateProject
import io.github.artcraftandroid.capcraft.core.listProjects
import io.github.artcraftandroid.capcraft.core.renameProject
import io.github.artcraftandroid.capcraft.engine.Threads
import io.github.artcraftandroid.capcraft.engine.LogSection
import io.github.artcraftandroid.capcraft.engine.LogSections
import io.github.artcraftandroid.capcraft.engine.redactLog
import io.github.artcraftandroid.capcraft.engine.clock
import io.github.artcraftandroid.capcraft.engine.userMessage
import io.github.artcraftandroid.capcraft.ui.Glyph
import io.github.artcraftandroid.capcraft.ui.LucideIcons
import io.github.artcraftandroid.capcraft.ui.MaterialIcons
import io.github.artcraftandroid.capcraft.ui.Palette
import io.github.artcraftandroid.capcraft.ui.Type
import io.github.artcraftandroid.capcraft.ui.common.ConfirmDialog
import io.github.artcraftandroid.capcraft.ui.common.LastSession
import io.github.artcraftandroid.capcraft.ui.common.Toast
import java.nio.ByteBuffer
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The home screens' colours: light, as the reference's are, or dark while the phone is in dark mode.
 * The editor is dark either way.
 */
private class HomeColors(
    val dark: Boolean,
    val Background: Color,
    val Ink: Color,
    /** A glyph on an [Ink] square. */
    val OnInk: Color,
    val Muted: Color,
    val Hairline: Color,
    val Tile: Color,
    /** The create cards over the picture. */
    val Card: Color,
    /** Sheets and dialogs over the tabs. */
    val Sheet: Color,
    /** Text fields and Cancel buttons. */
    val Field: Color,
    /** The handle at the top of a sheet. */
    val Grabber: Color,
    /** Tick rings, the clear button and small rules. */
    val Ring: Color,
    /** The card at the end of the recent strip. */
    val More: Color,
    /** The tools pages' wash, top to bottom, and their round buttons. */
    val Wash: List<Color>,
    val Round: Color,
)

private val LightHome = HomeColors(
    dark = false,
    Background = Color.White,
    Ink = Color(0xFF161823),
    OnInk = Color.White,
    Muted = Color(0xFF8A8B91),
    Hairline = Color(0xFFECECEE),
    Tile = Color(0xFFF1F1F3),
    Card = Color(0xC7FFFFFF),
    Sheet = Color.White,
    Field = Color(0xFFF1F2F4),
    Grabber = Color(0xFFDADADD),
    Ring = Color(0xFFC4C4C8),
    More = Color(0xFFC6D1DB),
    Wash = listOf(Color(0xFFA6D3F2), Color(0xFFDDE3E8)),
    Round = Color(0xFFEFF2F5),
)

/** The same pages in the editor's blacks and greys. */
private val DarkHome = HomeColors(
    dark = true,
    Background = Palette.Black,
    Ink = Palette.Text,
    OnInk = Palette.Black,
    Muted = Color(0xFF9A9BA1),
    Hairline = Palette.Divider,
    Tile = Palette.Card,
    Card = Color(0xC71A1A1A),
    Sheet = Palette.Panel,
    Field = Palette.CardPressed,
    Grabber = Palette.DockBack,
    Ring = Color(0xFF5C5C60),
    More = Palette.CardPressed,
    Wash = listOf(Color(0xFF15293A), Color(0xFF0B0B0D)),
    Round = Color(0xFF262A30),
)

private val Home: HomeColors
    @Composable @ReadOnlyComposable get() = if (isSystemInDarkTheme()) DarkHome else LightHome

@Composable
@ReadOnlyComposable
private fun ink(size: Float, weight: FontWeight = FontWeight.Normal, color: Color = Home.Ink) =
    TextStyle(color = color, fontSize = size.sp, fontWeight = weight)

/** A new project's title: the date and a count for the day, as phone editors name new drafts ("1016-02"). */
private fun newProjectName(existing: List<ProjectSummary>): String {
    val day = SimpleDateFormat("MMdd", Locale.US).format(Date())
    val used = existing.mapNotNull { Regex("^$day-(\\d+)$").find(it.name)?.groupValues?.get(1)?.toIntOrNull() }
    return "%s-%02d".format(Locale.US, day, (used.maxOrNull() ?: 0) + 1)
}

/** A home shortcut: the tool that opens on the media picked for it; the label is a string resource. */
private class Shortcut(val id: String, val label: Int, val icon: ImageVector, val videoOnly: Boolean = true)

/**
 * The home tools, in the order the reference lists the ones that work on the phone alone. Shoot and
 * record hands over to the phone's camera; Audio tools opens a list of its own.
 */
private val SHORTCUTS = listOf(
    Shortcut("autocut", R.string.tool_autocut, LucideIcons.Clapperboard, videoOnly = false),
    Shortcut("retouch", R.string.tool_retouch, LucideIcons.Smile, videoOnly = false),
    Shortcut("phototools", R.string.tool_phototools, LucideIcons.Image, videoOnly = false),
    Shortcut("camera", R.string.tool_camera, LucideIcons.Camera),
    Shortcut("enhance", R.string.tool_enhance, LucideIcons.WandSparkles, videoOnly = false),
    Shortcut("cover", R.string.tool_cover, LucideIcons.ImagePlay),
    Shortcut("captions", R.string.tool_captions, LucideIcons.Captions),
    Shortcut("removebg", R.string.tool_removebg, LucideIcons.UserRoundX, videoOnly = false),
    Shortcut("speed", R.string.tool_speed, LucideIcons.Gauge),
    Shortcut("audiotools", R.string.tool_audiotools, LucideIcons.AudioLines),
)

/** Photo tools' list: each a tool, its name and its deed as string resources. */
private val PHOTO_TOOLS = listOf(
    Triple("collage", R.string.pt_collage, R.string.pt_collage_desc),
    Triple("lighting", R.string.pt_lighting, R.string.pt_lighting_desc),
    Triple("framecapture", R.string.pt_framecapture, R.string.pt_framecapture_desc),
)

/** Audio tools' list: each a tool the picked video opens on, its name and its deed as resources. */
private val AUDIO_TOOLS = listOf(
    Triple("record", R.string.at_record, R.string.at_record_desc),
    Triple("noise", R.string.at_noise, R.string.at_noise_desc),
    Triple("enhancevoice", R.string.at_enhancevoice, R.string.at_enhancevoice_desc),
    Triple("extract", R.string.at_extract, R.string.at_extract_desc),
)

@Composable
fun HomeScreen(
    shared: List<Uri>,
    consumeShared: () -> Unit,
    open: (path: String, incoming: List<Uri>, then: String?) -> Unit,
) {
    val scope = rememberCoroutineScope()
    // words the callbacks reach from outside composition, read once here
    val noCamera = stringResource(R.string.home_no_camera)
    val movedToTrash = stringResource(R.string.home_moved_to_trash)
    val restored = stringResource(R.string.home_restored)
    var projects by remember { mutableStateOf<List<ProjectSummary>?>(null) }
    var refresh by remember { mutableStateOf(0) }
    var menuFor by remember { mutableStateOf<ProjectSummary?>(null) }
    var renaming by remember { mutableStateOf<ProjectSummary?>(null) }
    var deleting by remember { mutableStateOf<ProjectSummary?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    var licences by remember { mutableStateOf(false) }
    var about by remember { mutableStateOf(false) }
    var settingsOpen by remember { mutableStateOf(false) }
    var logsOpen by remember { mutableStateOf(false) }
    /** 0 Edit, 1 Projects, 2 Me. */
    var tab by remember { mutableIntStateOf(0) }
    var searching by remember { mutableStateOf(false) }
    /** Projects ticked in Select; null when not selecting. */
    var managing by remember { mutableStateOf<Set<String>?>(null) }
    var deletingMany by remember { mutableStateOf(false) }
    /** The trash: projects deleted in the last thirty days. */
    var trash by remember { mutableStateOf<List<ProjectSummary>?>(null) }
    var showingTrash by remember { mutableStateOf(false) }
    var trashMenu by remember { mutableStateOf<ProjectSummary?>(null) }
    var purging by remember { mutableStateOf<ProjectSummary?>(null) }

    // the Projects tab, however it is reached, takes the mark of the project just edited off
    // Projects can change outside this screen (a duplicate or a rename made by a connected assistant),
    // so the list is read again when the Projects tab is shown and when the app comes back to the front.
    LaunchedEffect(tab) {
        if (tab == 1) {
            JustEdited.path = null
            refresh++
        }
    }
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current
    androidx.compose.runtime.DisposableEffect(lifecycle) {
        val observer = androidx.lifecycle.LifecycleEventObserver { _, event ->
            if (event == androidx.lifecycle.Lifecycle.Event.ON_RESUME) refresh++
        }
        lifecycle.lifecycle.addObserver(observer)
        onDispose { lifecycle.lifecycle.removeObserver(observer) }
    }

    // a project opened here is the one the Projects tab shows on coming back
    fun edit(path: String, incoming: List<Uri>, then: String?) {
        JustEdited.path = path
        open(path, incoming, then)
    }

    LaunchedEffect(refresh) {
        projects = withContext(Threads.commands) { runCatching { listProjects() }.getOrDefault(emptyList()) }
        trash = withContext(Threads.commands) { runCatching { listTrash() }.getOrDefault(emptyList()) }
    }

    // Light bars over the light pages, light icons over the picture at the top of Edit and over the
    // dark pages; dark again for the editor.
    val activity = LocalContext.current as? ComponentActivity
    val overPicture = tab == 0 && !licences && !about
    val dark = Home.dark
    DisposableEffect(activity, overPicture, dark) {
        activity?.enableEdgeToEdge(
            statusBarStyle = if (overPicture || dark) {
                SystemBarStyle.dark(android.graphics.Color.TRANSPARENT)
            } else {
                SystemBarStyle.light(android.graphics.Color.TRANSPARENT, android.graphics.Color.TRANSPARENT)
            },
            navigationBarStyle = if (dark) {
                SystemBarStyle.dark(android.graphics.Color.BLACK)
            } else {
                SystemBarStyle.light(android.graphics.Color.WHITE, android.graphics.Color.WHITE)
            },
        )
        onDispose {
            activity?.enableEdgeToEdge(
                statusBarStyle = SystemBarStyle.dark(android.graphics.Color.BLACK),
                navigationBarStyle = SystemBarStyle.dark(android.graphics.Color.BLACK),
            )
        }
    }

    /** The tool the next picked media is for (a shortcut), or null for a plain new project. */
    var tool by remember { mutableStateOf<String?>(null) }

    fun startProject(uris: List<Uri>, then: String?) {
        if (uris.isEmpty()) return
        scope.launch {
            runCatching {
                withContext(Threads.commands) {
                    val existing = projects ?: runCatching { listProjects() }.getOrDefault(emptyList())
                    createProject(newProjectName(existing), 1080u, 1920u, 30u)
                }
            }.onSuccess { edit(it.path, uris, then) }
                .onFailure { message = it.userMessage }
        }
    }

    // Files shared to the app become a project of their own.
    LaunchedEffect(shared) {
        if (shared.isNotEmpty()) {
            val uris = shared
            consumeShared()
            // shared files open plainly, whatever shortcut was last begun
            startProject(uris, null)
        }
    }

    /** The media picker for a new project; the shortcut belongs to this pick only, a cancelled pick forgets it. */
    fun pick(kinds: io.github.artcraftandroid.capcraft.ui.common.MediaKinds) =
        io.github.artcraftandroid.capcraft.ui.common.MediaPick.open(kinds, multiple = true, onCancel = { tool = null }) { uris ->
            val then = tool
            tool = null
            startProject(uris, then)
        }
    fun newVideo() = pick(io.github.artcraftandroid.capcraft.ui.common.MediaKinds.BOTH)
    fun shortcut(id: String, videoOnly: Boolean) {
        tool = id
        pick(if (videoOnly) io.github.artcraftandroid.capcraft.ui.common.MediaKinds.VIDEO else io.github.artcraftandroid.capcraft.ui.common.MediaKinds.BOTH)
    }

    var audioTools by remember { mutableStateOf(false) }
    var photoTools by remember { mutableStateOf(false) }
    // Shoot and record: the phone's camera records into our cache, and what it records starts a project
    val homeContext = LocalContext.current
    // a run that died with the editor in hand says so once; every edit had been saved as it was made
    LaunchedEffect(Unit) {
        LastSession.unfinished(homeContext)?.let { project ->
            val name = java.io.File(project).nameWithoutExtension
            message = homeContext.getString(R.string.home_reopened, name)
        }
    }
    var capture by remember { mutableStateOf<Uri?>(null) }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.CaptureVideo()) { recorded ->
        val uri = capture
        capture = null
        if (recorded && uri != null) startProject(listOf(uri), null)
    }
    fun shoot() {
        val folder = java.io.File(homeContext.cacheDir, "captures").apply { mkdirs() }
        val file = java.io.File(folder, "capture-${System.currentTimeMillis()}.mp4")
        val uri = androidx.core.content.FileProvider.getUriForFile(homeContext, homeContext.packageName + ".files", file)
        capture = uri
        runCatching { camera.launch(uri) }.onFailure {
            capture = null
            message = noCamera
        }
    }

    androidx.activity.compose.BackHandler(enabled = logsOpen || settingsOpen || tab != 0 || managing != null || searching) {
        when {
            logsOpen -> logsOpen = false
            settingsOpen -> settingsOpen = false
            managing != null -> managing = null
            searching -> searching = false
            else -> tab = 0
        }
    }

    Box(Modifier.fillMaxSize().background(Home.Background)) {
        Column(Modifier.fillMaxSize()) {
            Box(Modifier.weight(1f).fillMaxWidth()) {
                when {
                    logsOpen -> LogsScreen(onBack = { logsOpen = false })
                    settingsOpen -> SettingsScreen(
                        onBack = { settingsOpen = false },
                        onLogs = { logsOpen = true },
                        onLicences = { licences = true },
                        onAbout = { about = true },
                        onCleared = { message = it },
                    )
                    tab == 0 -> EditTab(
                        projects = projects.orEmpty(),
                        onNewVideo = ::newVideo,
                        onCaptions = {
                            // Edit photo: a photo of the phone's, opened as the editor's picture
                            tool = "photo"
                            io.github.artcraftandroid.capcraft.ui.common.MediaPick.open(
                                io.github.artcraftandroid.capcraft.ui.common.MediaKinds.IMAGE,
                                multiple = false,
                                onCancel = { tool = null },
                                // the picker's second tab, as the reference's photo editor has it
                                onCollage = { uris ->
                                    tool = null
                                    startProject(uris, "collage")
                                },
                            ) { uris ->
                                tool = null
                                startProject(uris, "photo")
                            }
                        },
                        onShortcut = {
                            when (it.id) {
                                "camera" -> shoot()
                                "audiotools" -> audioTools = true
                                "phototools" -> photoTools = true
                                else -> shortcut(it.id, it.videoOnly)
                            }
                        },
                        onOpen = { edit(it.path, emptyList(), null) },
                        onAllProjects = { tab = 1 },
                        onSearch = { tab = 1; searching = true },
                    )
                    tab == 1 -> ProjectsTab(
                        projects = projects,
                        searching = searching,
                        onSearching = { searching = it },
                        managing = managing,
                        onManaging = { managing = it },
                        onOpen = { edit(it.path, emptyList(), null) },
                        onMenu = { menuFor = it },
                        onCreate = ::newVideo,
                        trash = trash,
                        showingTrash = showingTrash,
                        onShowTrash = { showingTrash = it; managing = null },
                        onTrashMenu = { trashMenu = it },
                    )
                    else -> MeTab(onSettings = { settingsOpen = true }, onMessage = { message = it })
                }
            }
            val picked = managing
            if (picked != null && tab == 1) {
                SelectBar(
                    all = picked.size == projects.orEmpty().size,
                    count = picked.size,
                    onAll = { managing = if (picked.size == projects.orEmpty().size) emptySet() else projects.orEmpty().map { it.path }.toSet() },
                    onDelete = { deletingMany = true },
                )
            } else if (!settingsOpen && !logsOpen) {
                BottomBar(tab, latest = projects?.firstOrNull { it.path == JustEdited.path }) {
                    tab = it
                    searching = false
                }
            }
        }

        if (audioTools) {
            ToolsSheet(stringResource(R.string.tool_audiotools), AUDIO_TOOLS, onClose = { audioTools = false }) { id ->
                audioTools = false
                shortcut(id, videoOnly = true)
            }
        }
        if (photoTools) {
            ToolsSheet(stringResource(R.string.tool_phototools), PHOTO_TOOLS, onClose = { photoTools = false }) { id ->
                photoTools = false
                val kinds = when (id) {
                    "collage" -> io.github.artcraftandroid.capcraft.ui.common.MediaKinds.BOTH
                    "lighting" -> io.github.artcraftandroid.capcraft.ui.common.MediaKinds.IMAGE
                    else -> io.github.artcraftandroid.capcraft.ui.common.MediaKinds.VIDEO
                }
                io.github.artcraftandroid.capcraft.ui.common.MediaPick.open(kinds, multiple = id == "collage", onCancel = {}) { uris ->
                    startProject(uris.take(9), id)
                }
            }
        }

        if (deletingMany) {
            val picked = managing.orEmpty()
            HomeConfirm(
                text = stringResource(R.string.home_move_many_confirm, picked.size),
                confirm = stringResource(R.string.common_move),
                onDismiss = { deletingMany = false },
            ) {
                deletingMany = false
                managing = null
                scope.launch {
                    withContext(Threads.commands) { picked.forEach { runCatching { trashProject(it) } } }
                    message = movedToTrash
                    refresh++
                }
            }
        }
        menuFor?.let { p ->
            ProjectSheet(
                p,
                onDismiss = { menuFor = null },
                onRename = { menuFor = null; renaming = p },
                onDuplicate = {
                    menuFor = null
                    scope.launch {
                        runCatching { withContext(Threads.commands) { duplicateProject(p.path, p.name) } }
                            .onFailure { message = it.userMessage }
                        refresh++
                    }
                },
                onDelete = { menuFor = null; deleting = p },
            )
        }
        renaming?.let { p ->
            RenameSheet(p.name, onDismiss = { renaming = null }) { name ->
                renaming = null
                scope.launch {
                    runCatching { withContext(Threads.commands) { renameProject(p.path, name) } }
                        .onFailure { message = it.userMessage }
                    refresh++
                }
            }
        }
        deleting?.let { p ->
            HomeConfirm(
                text = stringResource(R.string.home_move_confirm),
                confirm = stringResource(R.string.common_move),
                onDismiss = { deleting = null },
            ) {
                deleting = null
                scope.launch {
                    runCatching { withContext(Threads.commands) { trashProject(p.path) } }
                        .onSuccess { message = movedToTrash }
                        .onFailure { message = it.userMessage }
                    refresh++
                }
            }
        }
        trashMenu?.let { p ->
            TrashSheet(
                p,
                onDismiss = { trashMenu = null },
                onRestore = {
                    trashMenu = null
                    scope.launch {
                        runCatching { withContext(Threads.commands) { restoreProject(p.path) } }
                            .onSuccess { message = restored }
                            .onFailure { message = it.userMessage }
                        refresh++
                    }
                },
                onDelete = { trashMenu = null; purging = p },
            )
        }
        purging?.let { p ->
            HomeConfirm(
                text = stringResource(R.string.home_delete_forever_confirm),
                confirm = stringResource(R.string.common_delete),
                onDismiss = { purging = null },
            ) {
                purging = null
                scope.launch {
                    runCatching { withContext(Threads.commands) { deleteProject(p.path) } }
                        .onFailure { message = it.userMessage }
                    refresh++
                }
            }
        }
        if (about) AboutScreen(onBack = { about = false })
        if (licences) LicencesScreen(onBack = { licences = false })
        Toast(message) { message = null }
    }
}

// ── Edit ──

@Composable
private fun EditTab(
    projects: List<ProjectSummary>,
    onNewVideo: () -> Unit,
    onCaptions: () -> Unit,
    onShortcut: (Shortcut) -> Unit,
    onOpen: (ProjectSummary) -> Unit,
    onAllProjects: () -> Unit,
    onSearch: () -> Unit,
) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
        Box(Modifier.fillMaxWidth()) {
            HeroArt(Modifier.matchParentSize())
            Column(Modifier.fillMaxWidth().statusBarsPadding()) {
                Row(Modifier.fillMaxWidth().height(48.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Spacer(Modifier.weight(1f))
                    Box(Modifier.size(44.dp).clip(RoundedCornerShape(22.dp)).clickable(onClick = onSearch), contentAlignment = Alignment.Center) {
                        Glyph(LucideIcons.Search, Color.White, size = 24.dp, description = stringResource(R.string.projects_search))
                    }
                }
                Spacer(Modifier.height(176.dp))
                Column(Modifier.padding(horizontal = 16.dp).clickable(onClick = onNewVideo)) {
                    Text(stringResource(R.string.home_ready), style = ink(14f, color = Color.White.copy(alpha = 0.92f)))
                    Spacer(Modifier.height(2.dp))
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(stringResource(R.string.home_next_video), style = ink(21f, FontWeight.Bold, Color.White))
                        Spacer(Modifier.width(6.dp))
                        Box(Modifier.size(18.dp).clip(RoundedCornerShape(4.dp)).background(Color.White.copy(alpha = 0.3f)), contentAlignment = Alignment.Center) {
                            Glyph(LucideIcons.ChevronRight, Color.White, size = 14.dp)
                        }
                    }
                }
                Spacer(Modifier.height(16.dp))
                Row(Modifier.fillMaxWidth().height(112.dp).padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    CreateCard(stringResource(R.string.home_new_video), Modifier.weight(1.7f), onNewVideo) {
                        Glyph(LucideIcons.Plus, Home.OnInk, size = 18.dp)
                    }
                    CreateCard(stringResource(R.string.home_edit_photo), Modifier.weight(1f), onCaptions) {
                        Glyph(LucideIcons.Image, Home.OnInk, size = 16.dp)
                    }
                }
                Spacer(Modifier.height(16.dp))
            }
        }
        if (projects.isNotEmpty()) {
            // the recent projects scroll under a narrow card pinned at the right that opens them all,
            // as the reference's strip
            Box(Modifier.fillMaxWidth()) {
                LazyRow(
                    contentPadding = PaddingValues(start = 16.dp, end = 70.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    items(projects.take(12), key = { it.path }) { p -> StripTile(p) { onOpen(p) } }
                }
                Box(
                    Modifier.align(Alignment.CenterEnd).padding(end = 16.dp).size(46.dp, 70.dp)
                        .clip(RoundedCornerShape(6.dp)).background(Home.More).clickable(onClick = onAllProjects),
                    contentAlignment = Alignment.Center,
                ) { Glyph(LucideIcons.ChevronRight, Color.White, size = 24.dp, description = stringResource(R.string.home_all_projects_cd)) }
            }
            Spacer(Modifier.height(12.dp))
        }
        SHORTCUTS.chunked(3).forEach { row ->
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
                row.forEach { s ->
                    Column(
                        Modifier.weight(1f).clip(RoundedCornerShape(10.dp)).clickable { onShortcut(s) }.padding(vertical = 22.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Glyph(s.icon, Home.Ink, size = 26.dp)
                        Spacer(Modifier.height(10.dp))
                        Text(stringResource(s.label), style = ink(13f), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                repeat(3 - row.size) { Spacer(Modifier.weight(1f)) }
            }
        }
        Spacer(Modifier.height(16.dp))
    }
}

/**
 * Audio tools: a frosted page over Home, its tools listed at the foot with a line each, and a round
 * button to close it, as the reference shows its own.
 */
@Composable
private fun ToolsSheet(title: String, tools: List<Triple<String, Int, Int>>, onClose: () -> Unit, onTool: (String) -> Unit) {
    androidx.activity.compose.BackHandler(onBack = onClose)
    Box(
        Modifier.fillMaxSize()
            .background(Brush.verticalGradient(Home.Wash))
            .clickable(interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }, indication = null) {},
    ) {
        Column(Modifier.align(Alignment.BottomStart).fillMaxWidth().navigationBarsPadding().padding(start = 24.dp, end = 24.dp, bottom = 24.dp)) {
            Text(title, style = ink(22f, FontWeight.Bold))
            Spacer(Modifier.height(18.dp))
            tools.forEach { (id, name, line) ->
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable { onTool(id) }.padding(vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Box(Modifier.size(52.dp).clip(androidx.compose.foundation.shape.CircleShape).background(Home.Round), contentAlignment = Alignment.Center) {
                        Glyph(
                            when (id) {
                                "record" -> LucideIcons.Mic
                                "noise" -> LucideIcons.AudioWaveform
                                "enhancevoice" -> LucideIcons.MicVocal
                                "collage" -> LucideIcons.LayoutTemplate
                                "lighting" -> LucideIcons.Lightbulb
                                "framecapture" -> LucideIcons.ImagePlay
                                else -> LucideIcons.AudioLines
                            },
                            Home.Ink,
                            size = 22.dp,
                        )
                    }
                    Spacer(Modifier.width(16.dp))
                    Column {
                        Text(stringResource(name), style = ink(16f, FontWeight.Medium))
                        Text(stringResource(line), style = ink(13f, color = Home.Muted))
                    }
                }
                Spacer(Modifier.height(8.dp))
            }
            Spacer(Modifier.height(4.dp))
            Box(
                Modifier.size(52.dp).clip(androidx.compose.foundation.shape.CircleShape).background(Home.Round).clickable(onClick = onClose),
                contentAlignment = Alignment.Center,
            ) { Glyph(LucideIcons.X, Home.Ink, size = 20.dp, description = stringResource(R.string.common_close_cd)) }
        }
    }
}

/**
 * The picture at the top of Edit, our own: a cyan-to-violet wash with a few tilted frames, as of
 * clips on a timeline, fading to the page's colour at the bottom.
 */
@Composable
private fun HeroArt(modifier: Modifier) {
    val page = Home.Background
    Canvas(modifier) {
        val w = size.width
        val h = size.height
        drawRect(Brush.linearGradient(listOf(Color(0xFF27B9D9), Color(0xFF5C9CF0), Color(0xFF8B7CF2)), Offset.Zero, Offset(w, h * 0.8f)))
        drawCircle(Brush.radialGradient(listOf(Color(0x66FFFFFF), Color.Transparent), Offset(w * 0.85f, h * 0.12f), w * 0.5f), w * 0.5f, Offset(w * 0.85f, h * 0.12f))
        drawCircle(Brush.radialGradient(listOf(Color(0x40FFE4F2), Color.Transparent), Offset(w * 0.1f, h * 0.45f), w * 0.45f), w * 0.45f, Offset(w * 0.1f, h * 0.45f))
        // a strip of frames running up the picture
        rotate(-14f, Offset(w * 0.6f, h * 0.3f)) {
            val fw = w * 0.2f
            val fh = fw * 0.62f
            for (row in 0 until 2) {
                for (i in -1 until 6) {
                    val x = i * (fw + w * 0.025f) + row * fw * 0.5f
                    val y = h * 0.16f + row * (fh + w * 0.03f)
                    drawRoundRect(Color.White.copy(alpha = if ((i + row) % 3 == 0) 0.34f else 0.16f), Offset(x, y), Size(fw, fh), CornerRadius(fw * 0.08f))
                }
            }
        }
        // the page coming up under the cards
        drawRect(Brush.verticalGradient(listOf(page.copy(alpha = 0f), page), startY = h * 0.68f, endY = h))
    }
}

/** A create card over the picture: a dark rounded square with the glyph, the label under it. */
@Composable
private fun CreateCard(label: String, modifier: Modifier, onClick: () -> Unit, glyph: @Composable () -> Unit) {
    Column(
        modifier.fillMaxSize().clip(RoundedCornerShape(12.dp)).background(Home.Card).clickable(onClick = onClick),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Box(Modifier.size(26.dp).clip(RoundedCornerShape(6.dp)).background(Home.Ink), contentAlignment = Alignment.Center) { glyph() }
        Spacer(Modifier.height(10.dp))
        Text(label, style = ink(15f, FontWeight.Medium), maxLines = 1)
    }
}

/** A recent project in the strip: its cover, its name over the bottom. */
@Composable
private fun StripTile(p: ProjectSummary, onClick: () -> Unit) {
    val cover = rememberCover(p)
    Box(Modifier.size(70.dp).clip(RoundedCornerShape(6.dp)).background(Home.Tile).clickable(onClick = onClick)) {
        cover?.let { Image(it.asImageBitmap(), contentDescription = null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize()) }
        Box(Modifier.fillMaxWidth().height(28.dp).align(Alignment.BottomCenter).background(Brush.verticalGradient(listOf(Color.Transparent, Color(0x99000000)))))
        Row(Modifier.align(Alignment.BottomStart).padding(horizontal = 5.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Glyph(if (isPhoto(p)) LucideIcons.Image else LucideIcons.Scissors, Color.White, size = 10.dp)
            Spacer(Modifier.width(3.dp))
            Text(p.name.ifBlank { stringResource(R.string.projects_untitled) }, style = ink(10.5f, FontWeight.Medium, Color.White), maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun rememberCover(p: ProjectSummary): android.graphics.Bitmap? {
    val cover by produceState<android.graphics.Bitmap?>(null, p.cover, p.modifiedMs) {
        value = p.cover?.let { path ->
            withContext(Threads.thumbnails) {
                runCatching { BitmapFactory.decodeFile(path, BitmapFactory.Options().apply { inSampleSize = 2 }) }.getOrNull()
            }
        }
    }
    return cover
}

// ── Projects ──

@Composable
private fun ProjectsTab(
    projects: List<ProjectSummary>?,
    searching: Boolean,
    onSearching: (Boolean) -> Unit,
    managing: Set<String>?,
    onManaging: (Set<String>?) -> Unit,
    onOpen: (ProjectSummary) -> Unit,
    onMenu: (ProjectSummary) -> Unit,
    onCreate: () -> Unit,
    trash: List<ProjectSummary>?,
    showingTrash: Boolean,
    onShowTrash: (Boolean) -> Unit,
    onTrashMenu: (ProjectSummary) -> Unit,
) {
    var query by remember { mutableStateOf("") }
    // All, Video and Photo, as the reference's chips sort its projects
    var kind by remember { mutableIntStateOf(0) }
    val shown = projects?.let { list ->
        val sorted = when (kind) {
            1 -> list.filter { !isPhoto(it) }
            2 -> list.filter { isPhoto(it) }
            else -> list
        }
        if (searching && query.isNotBlank()) sorted.filter { it.name.contains(query.trim(), ignoreCase = true) } else sorted
    }
    Box(Modifier.fillMaxSize()) {
        Column(Modifier.fillMaxSize().statusBarsPadding()) {
            Row(Modifier.fillMaxWidth().height(56.dp).padding(start = 16.dp, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                if (searching) {
                    val focus = remember { FocusRequester() }
                    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
                    Row(
                        Modifier.weight(1f).height(38.dp).clip(RoundedCornerShape(8.dp)).background(Home.Tile).padding(horizontal = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Glyph(LucideIcons.Search, Home.Muted, size = 18.dp)
                        Spacer(Modifier.width(8.dp))
                        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                            if (query.isEmpty()) Text(stringResource(R.string.projects_search), style = ink(15f, color = Home.Muted))
                            BasicTextField(
                                value = query,
                                onValueChange = { query = it },
                                singleLine = true,
                                textStyle = ink(15f),
                                cursorBrush = SolidColor(Palette.Accent),
                                modifier = Modifier.fillMaxWidth().focusRequester(focus),
                            )
                        }
                    }
                    Text(
                        stringResource(R.string.common_cancel),
                        style = ink(15f),
                        modifier = Modifier.clickable { query = ""; onSearching(false) }.padding(horizontal = 10.dp, vertical = 8.dp),
                    )
                } else {
                    Text(stringResource(R.string.tab_projects), style = ink(22f, FontWeight.Bold), modifier = Modifier.weight(1f))
                    Box(Modifier.size(44.dp).clip(RoundedCornerShape(22.dp)).clickable { onSearching(true) }, contentAlignment = Alignment.Center) {
                        Glyph(LucideIcons.Search, Home.Ink, size = 24.dp, description = stringResource(R.string.projects_search))
                    }
                }
            }
            // the shelves along the top, as the reference has its Local and Trash
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
                listOf(stringResource(R.string.projects_local) to false, stringResource(R.string.projects_trash) to true).forEach { (label, isTrash) ->
                    val on = showingTrash == isTrash
                    Column(
                        Modifier.clickable { onShowTrash(isTrash) }.padding(horizontal = 10.dp, vertical = 8.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Text(label, style = ink(15f, if (on) FontWeight.SemiBold else FontWeight.Normal, if (on) Home.Ink else Home.Muted))
                        Spacer(Modifier.height(6.dp))
                        Box(Modifier.size(28.dp, 2.dp).background(if (on) Home.Ink else Color.Transparent))
                    }
                }
            }
            Box(Modifier.fillMaxWidth().height(1.dp).background(Home.Hairline))
            if (showingTrash) {
                Text(
                    stringResource(R.string.projects_trash_note),
                    style = ink(13f, color = Home.Muted),
                    modifier = Modifier.padding(start = 16.dp, top = 10.dp, bottom = 4.dp),
                )
                val bin = trash
                when {
                    bin == null -> Unit
                    bin.isEmpty() -> Box(Modifier.fillMaxWidth().padding(top = 96.dp), contentAlignment = Alignment.Center) {
                        Text(stringResource(R.string.projects_trash_empty), style = ink(14f, color = Home.Muted))
                    }
                    else -> LazyColumn(Modifier.fillMaxSize()) {
                        items(bin, key = { it.path }) { p -> ProjectRow(p, ticked = null, onOpen = { onTrashMenu(p) }, onMenu = { onTrashMenu(p) }) }
                    }
                }
                return@Column
            }
            if (!projects.isNullOrEmpty()) {
                Row(Modifier.fillMaxWidth().padding(start = 16.dp, top = 12.dp, bottom = 2.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(stringResource(R.string.projects_all), stringResource(R.string.projects_video), stringResource(R.string.projects_photo)).forEachIndexed { i, name ->
                        Box(
                            Modifier.height(34.dp).clip(RoundedCornerShape(8.dp))
                                .border(if (i == kind) 1.5.dp else 1.dp, if (i == kind) Home.Ink else Home.Hairline, RoundedCornerShape(8.dp))
                                .clickable { kind = i }.padding(horizontal = 18.dp),
                            contentAlignment = Alignment.Center,
                        ) { Text(name, style = ink(14f, if (i == kind) FontWeight.Medium else FontWeight.Normal)) }
                    }
                }
                val count = shown?.size ?: projects.size
                Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 8.dp, top = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text(stringResource(R.string.projects_count, count), style = ink(16f, FontWeight.Medium), modifier = Modifier.weight(1f))
                    Text(
                        if (managing == null) stringResource(R.string.projects_select) else stringResource(R.string.projects_done),
                        style = ink(15f, color = Home.Muted),
                        modifier = Modifier.clickable { onManaging(if (managing == null) emptySet() else null) }.padding(8.dp),
                    )
                }
            }
            when {
                shown == null -> Box(Modifier.fillMaxWidth().padding(32.dp), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator(color = Palette.Accent, modifier = Modifier.size(28.dp), strokeWidth = 2.dp)
                }
                shown.isEmpty() -> Box(Modifier.fillMaxWidth().padding(top = 96.dp), contentAlignment = Alignment.Center) {
                    Text(
                        if (searching && query.isNotBlank()) stringResource(R.string.projects_none_found) else stringResource(R.string.projects_none_yet),
                        style = ink(14f, color = Home.Muted),
                    )
                }
                else -> LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 88.dp)) {
                    items(shown, key = { it.path }) { p ->
                        ProjectRow(
                            p,
                            ticked = managing?.contains(p.path),
                            onOpen = {
                                val m = managing
                                if (m != null) onManaging(if (p.path in m) m - p.path else m + p.path) else onOpen(p)
                            },
                            onMenu = { onMenu(p) },
                        )
                    }
                }
            }
        }
        if (managing == null && !showingTrash) {
            Row(
                Modifier
                    .align(Alignment.BottomEnd)
                    .padding(end = 14.dp, bottom = 14.dp)
                    .height(48.dp)
                    .clip(RoundedCornerShape(24.dp))
                    .background(Palette.Accent)
                    .clickable(onClick = onCreate)
                    .padding(start = 14.dp, end = 18.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Box(Modifier.size(20.dp).clip(RoundedCornerShape(5.dp)).background(Color.White), contentAlignment = Alignment.Center) {
                    Glyph(LucideIcons.Plus, Palette.Accent, size = 16.dp)
                }
                Spacer(Modifier.width(8.dp))
                Text(stringResource(R.string.common_create), style = ink(17f, FontWeight.Medium, Color.White))
            }
        }
    }
}

/** Whether [p] was made as a photo (Edit photo, Smart lighting, a collage of photos). */
private fun isPhoto(p: ProjectSummary) = java.io.File(p.path, io.github.artcraftandroid.capcraft.ui.editor.PHOTO_MARK).exists()

@Composable
private fun ProjectRow(p: ProjectSummary, ticked: Boolean?, onOpen: () -> Unit, onMenu: () -> Unit) {
    val cover = rememberCover(p)
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onOpen).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(74.dp).clip(RoundedCornerShape(6.dp)).background(Home.Tile), contentAlignment = Alignment.Center) {
            if (cover != null) {
                Image(cover.asImageBitmap(), contentDescription = null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize())
            } else {
                Glyph(LucideIcons.Film, Home.Muted, size = 24.dp)
            }
        }
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(p.name.ifBlank { stringResource(R.string.projects_untitled) }, style = ink(15f, FontWeight.SemiBold), maxLines = 1, overflow = TextOverflow.Ellipsis)
            Spacer(Modifier.height(4.dp))
            Text(stamp(p.modifiedMs), style = ink(13f, color = Home.Muted))
            Spacer(Modifier.height(4.dp))
            Row(verticalAlignment = Alignment.CenterVertically) {
                // a photo project shows a picture and its size alone, as the reference lists them
                val photo = isPhoto(p)
                Glyph(if (photo) LucideIcons.Image else LucideIcons.Scissors, Home.Muted, size = 12.dp)
                Spacer(Modifier.width(4.dp))
                Text(size(p.sizeBytes), style = ink(13f, color = Home.Muted))
                if (!photo) {
                    Box(Modifier.padding(horizontal = 6.dp).size(1.dp, 10.dp).background(Home.Ring))
                    Text(clock(p.durationUs), style = ink(13f, color = Home.Muted))
                }
            }
        }
        if (ticked == null) {
            Box(Modifier.size(40.dp).clip(RoundedCornerShape(20.dp)).clickable(onClick = onMenu), contentAlignment = Alignment.Center) {
                Glyph(LucideIcons.Ellipsis, Home.Muted, size = 20.dp, description = stringResource(R.string.projects_more_cd))
            }
        } else {
            Box(
                Modifier.size(24.dp).clip(RoundedCornerShape(12.dp))
                    .background(if (ticked) Palette.Accent else Color.Transparent)
                    .then(if (ticked) Modifier else Modifier.border(1.5.dp, Home.Ring, RoundedCornerShape(12.dp))),
                contentAlignment = Alignment.Center,
            ) {
                if (ticked) Glyph(LucideIcons.Check, Color.White, size = 16.dp)
            }
            Spacer(Modifier.width(8.dp))
        }
    }
}

/** When a project was last changed, in the phone's own order of day, month and year. */
private fun stamp(ms: Long): String {
    val pattern = android.text.format.DateFormat.getBestDateTimePattern(Locale.getDefault(), "MMddyyyyHHmm").replace(", ", " ")
    return SimpleDateFormat(pattern, Locale.getDefault()).format(Date(ms))
}

private fun size(bytes: Long): String = when {
    bytes >= 1L shl 30 -> "%.0fGB".format(bytes / (1L shl 30).toDouble())
    bytes >= 1L shl 20 -> "%.0fMB".format(bytes / (1L shl 20).toDouble())
    else -> "%.0fKB".format(bytes / 1024.0)
}

/** In Select, in place of the tab bar: all or none, and delete the ticked. */
@Composable
private fun SelectBar(all: Boolean, count: Int, onAll: () -> Unit, onDelete: () -> Unit) {
    Column(Modifier.fillMaxWidth().background(Home.Background).navigationBarsPadding()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Home.Hairline))
        Row(Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(if (all) stringResource(R.string.select_none) else stringResource(R.string.select_all), style = ink(15f), modifier = Modifier.clickable(onClick = onAll).padding(8.dp))
            Spacer(Modifier.weight(1f))
            Text(
                stringResource(R.string.select_delete, count),
                style = ink(15f, FontWeight.SemiBold, if (count == 0) Home.Muted else Palette.Danger),
                modifier = Modifier.clickable(enabled = count > 0, onClick = onDelete).padding(8.dp),
            )
        }
    }
}

/** The project last opened in the editor this run, until the Projects tab is opened. */
private object JustEdited {
    var path by mutableStateOf<String?>(null)
}

/**
 * The tabs along the bottom. Projects shows the cover of the project just edited until it is opened,
 * and a filled folder while it is the one open, and Edit solid scissors while open, as the
 * reference's bar does.
 */
@Composable
private fun BottomBar(tab: Int, latest: ProjectSummary?, onTab: (Int) -> Unit) {
    val cover = latest?.let { rememberCover(it) }
    Column(Modifier.fillMaxWidth().background(Home.Background).navigationBarsPadding()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(Home.Hairline))
        Row(Modifier.fillMaxWidth().height(58.dp)) {
            listOf(
                Triple(stringResource(R.string.tab_edit), LucideIcons.Scissors, 0),
                Triple(stringResource(R.string.tab_projects), LucideIcons.Folder, 1),
                Triple(stringResource(R.string.tab_me), LucideIcons.UserRound, 2),
            ).forEach { (label, icon, i) ->
                val on = tab == i
                Column(
                    Modifier.weight(1f).fillMaxSize().clickable { onTab(i) },
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                ) {
                    when {
                        i == 1 && on -> Glyph(MaterialIcons.FolderFill, Home.Ink, size = 25.dp)
                        i == 0 && on -> Glyph(MaterialIcons.ContentCut, Home.Ink, size = 24.dp)
                        i == 1 && cover != null -> Image(
                            cover.asImageBitmap(),
                            contentDescription = null,
                            contentScale = ContentScale.Crop,
                            modifier = Modifier.size(23.dp).clip(RoundedCornerShape(6.dp)),
                        )
                        else -> Glyph(icon, if (on) Home.Ink else Home.Muted, size = 23.dp)
                    }
                    Spacer(Modifier.height(3.dp))
                    Text(label, style = ink(11f, if (on) FontWeight.SemiBold else FontWeight.Normal, if (on) Home.Ink else Home.Muted))
                }
            }
        }
    }
}

// ── Me and Settings ──

/** Me stays independent; its settings destination is the gear at the top right. */
@Composable
private fun MeTab(onSettings: () -> Unit, onMessage: (String) -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val prefs = remember { context.getSharedPreferences("profile", android.content.Context.MODE_PRIVATE) }
    var name by remember { mutableStateOf(prefs.getString("name", "") ?: "") }
    var joinedAt by remember { mutableLongStateOf(prefs.getLong("joined", -1L)) }
    var naming by remember { mutableStateOf(false) }
    var mediaVersion by remember { mutableIntStateOf(0) }
    var menu by remember { mutableStateOf(false) }
    var cropping by remember { mutableStateOf<Uri?>(null) }
    var croppingMoving by remember { mutableStateOf(false) }
    val hasMedia = remember(mediaVersion) { hasProfileMedia(context) }

    LaunchedEffect(joinedAt) {
        if (joinedAt < 0L) {
            joinedAt = System.currentTimeMillis()
            prefs.edit().putLong("joined", joinedAt).apply()
        }
    }

    Column(Modifier.fillMaxSize().statusBarsPadding()) {
        Row(Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(stringResource(R.string.me_title), style = ink(22f, FontWeight.Bold))
            Spacer(Modifier.weight(1f))
            Box(Modifier.size(44.dp).clickable(onClick = onSettings), contentAlignment = Alignment.Center) {
                Glyph(LucideIcons.Settings, Home.Ink, size = 23.dp, description = stringResource(R.string.settings_title))
            }
        }
        // The picture sits beside the name, as the big profiles' own do: the circle,
        // the editable name over it, and the joined date under that.
        Row(Modifier.padding(start = 16.dp, top = 8.dp, end = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Box {
                Box(
                    Modifier.size(96.dp).clip(CircleShape).background(Home.Tile).clickable { menu = true },
                    contentAlignment = Alignment.Center,
                ) {
                    ProfileMedia(mediaVersion, Modifier.fillMaxSize())
                }
                Box(
                    Modifier.align(Alignment.BottomEnd).size(28.dp).clip(CircleShape)
                        .background(Home.Sheet).border(1.dp, Home.Hairline, CircleShape)
                        .clickable { menu = true },
                    contentAlignment = Alignment.Center,
                ) {
                    Glyph(LucideIcons.Ellipsis, Home.Ink, size = 16.dp, description = stringResource(R.string.me_profile_options_cd))
                }
            }
            Spacer(Modifier.width(14.dp))
            Column(Modifier.weight(1f)) {
                Row(Modifier.clickable { naming = true }, verticalAlignment = Alignment.CenterVertically) {
                    val shown = name.trim()
                    if (shown.isEmpty()) {
                        Text(stringResource(R.string.me_add_name), style = ink(20f, color = Home.Muted))
                        Spacer(Modifier.width(6.dp))
                        Glyph(LucideIcons.Pencil, Home.Muted, size = 16.dp, description = stringResource(R.string.me_name_cd))
                    } else {
                        Text(shown, style = ink(20f, FontWeight.SemiBold), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                Text(
                    stringResource(R.string.me_joined, SimpleDateFormat("MMM d, yyyy", Locale.getDefault()).format(Date(joinedAt))),
                    style = ink(13f, color = Home.Muted),
                )
            }
        }
    }

    if (naming) {
        RenameSheet(name, title = stringResource(R.string.me_name_title), onDismiss = { naming = false }) { typed ->
            naming = false
            name = typed.trim()
            prefs.edit().putString("name", name).apply()
        }
    }

    if (menu) {
        Scrim(onDismiss = { menu = false }, Alignment.BottomCenter) {
            Column(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)).background(Home.Sheet)
                    .navigationBarsPadding().padding(bottom = 12.dp),
            ) {
                Box(Modifier.align(Alignment.CenterHorizontally).padding(vertical = 8.dp).size(36.dp, 4.dp).clip(RoundedCornerShape(2.dp)).background(Home.Grabber))
                SheetRow(
                    LucideIcons.ImagePlus,
                    if (hasMedia) stringResource(R.string.me_change_picture) else stringResource(R.string.me_add_picture),
                ) {
                    menu = false
                    io.github.artcraftandroid.capcraft.ui.common.MediaPick.open(
                        io.github.artcraftandroid.capcraft.ui.common.MediaKinds.BOTH,
                        multiple = false,
                        onCancel = {},
                    ) { uris ->
                        val uri = uris.firstOrNull() ?: return@open
                        scope.launch {
                            // Both kinds go through the crop, as the big messengers' own: a still comes
                            // back re-made as the square; moving media comes back as the framing the
                            // circle keeps, its motion untouched.
                            val type = withContext(Dispatchers.IO) { context.contentResolver.getType(uri) ?: "" }
                            val moving = type.startsWith("video/") ||
                                (type in ANIMATED_MIMES && isAnimatedImage(context, uri))
                            cropping = uri
                            croppingMoving = moving
                        }
                    }
                }
                if (hasMedia) {
                    SheetRow(LucideIcons.Trash2, stringResource(R.string.me_remove_picture)) {
                        menu = false
                        scope.launch {
                            withContext(Dispatchers.IO) {
                                runCatching {
                                    listOf("profile.mp4", "profile.img", "profile.jpg")
                                        .forEach { java.io.File(context.filesDir, it).delete() }
                                    clearFraming(prefs)
                                }
                            }
                            mediaVersion++
                        }
                    }
                }
            }
        }
    }

    cropping?.let { uri ->
        ProfileCrop(
            source = uri,
            moving = croppingMoving,
            onResult = { result ->
                cropping = null
                croppingMoving = false
                scope.launch {
                    withContext(Dispatchers.IO) {
                        runCatching {
                            when (result) {
                                is ProfileCropResult.Still -> {
                                    clearFraming(prefs)
                                    listOf("profile.mp4", "profile.img")
                                        .forEach { java.io.File(context.filesDir, it).delete() }
                                    java.io.File(context.filesDir, "profile.jpg").outputStream().use { out ->
                                        result.bitmap.compress(Bitmap.CompressFormat.JPEG, 90, out)
                                    }
                                }
                                is ProfileCropResult.Moving -> {
                                    clearFraming(prefs)
                                    val problem = setProfile(context, uri)
                                    if (problem == null) {
                                        prefs.edit()
                                            .putFloat("framing_zoom", result.zoom)
                                            .putFloat("framing_x", result.across)
                                            .putFloat("framing_y", result.down)
                                            .apply()
                                    } else onMessage(problem)
                                }
                            }
                        }
                    }
                    mediaVersion++
                }
            },
            onDismiss = { cropping = null; croppingMoving = false },
        )
    }
}

@Composable
private fun SettingsScreen(
    onBack: () -> Unit,
    onLogs: () -> Unit,
    onLicences: () -> Unit,
    onAbout: () -> Unit,
    onCleared: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val version = remember { appVersion(context) }
    var cache by remember { mutableStateOf<Long?>(null) }
    var clearing by remember { mutableStateOf(false) }
    var agentSupported by remember { mutableStateOf(false) }
    var agentOn by remember { mutableStateOf(AgentAccess.isOn(context)) }
    var mcpOn by remember { mutableStateOf(McpAccess.isOn(context)) }
    var aiEdit by remember { mutableStateOf(AgentPermissions.canEdit(context)) }
    var cloudOn by remember { mutableStateOf(CloudLink.isOn(context)) }
    var relayAddress by remember { mutableStateOf(CloudLink.relayUrl(context).orEmpty()) }
    var showRelayDialog by remember { mutableStateOf(false) }
    var enableAfterSave by remember { mutableStateOf(false) }
    val cloudStatus by CloudLink.status.collectAsState()
    LaunchedEffect(Unit) { cache = withContext(Threads.commands) { cacheSize(context) } }
    LaunchedEffect(Unit) {
        agentSupported = AgentAccess.supported(context)
        if (agentSupported) AgentAccess.apply(context)
    }
    Page(stringResource(R.string.settings_title), onBack, trailing = {
        Box(Modifier.size(44.dp).clickable(onClick = onBack), contentAlignment = Alignment.Center) {
            Glyph(LucideIcons.Settings, Home.Ink, size = 23.dp, description = stringResource(R.string.settings_back_cd))
        }
    }) {
        Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState())) {
            SettingRow(stringResource(R.string.settings_clear_cache), cache?.let(::size) ?: stringResource(R.string.settings_calculating)) { clearing = true }
            if (agentSupported) {
                SettingSwitchRow(stringResource(R.string.settings_agent_access), stringResource(R.string.settings_agent_access_desc), agentOn) { want ->
                    scope.launch { if (AgentAccess.set(context, want)) agentOn = want }
                }
            }
            SettingSwitchRow(stringResource(R.string.settings_mcp_server), stringResource(R.string.settings_mcp_server_desc, McpAccess.URL), mcpOn) { want ->
                scope.launch { if (McpAccess.set(context, want)) mcpOn = want }
            }
            if (mcpOn) SettingRow(stringResource(R.string.settings_mcp_token), null) { copyMcpToken(context) }
            SettingSwitchRow(stringResource(R.string.settings_cloud_link), stringResource(R.string.settings_cloud_link_desc), cloudOn) { want ->
                // no relay address yet: ask for it first, then switch on
                if (want && relayAddress.isEmpty()) {
                    enableAfterSave = true
                    showRelayDialog = true
                } else if (CloudLink.set(context, want)) {
                    cloudOn = want
                }
            }
            // Editing sits under the cloud link because the assistant may reach Aurora through it;
            // it stays visible without the cloud link, since the USB server uses the same switch.
            SettingSwitchRow(stringResource(R.string.settings_ai_edit), stringResource(R.string.settings_ai_edit_desc), aiEdit, indented = true) { want ->
                AgentPermissions.setCanEdit(context, want)
                aiEdit = want
            }
            SettingRow(
                stringResource(R.string.settings_cloud_relay),
                relayAddress.removePrefix("https://").ifEmpty { stringResource(R.string.settings_cloud_relay_unset) },
            ) {
                enableAfterSave = false
                showRelayDialog = true
            }
            if (cloudOn) {
                SettingRow(stringResource(R.string.settings_cloud_status), stringResource(cloudStatusLabel(cloudStatus)), null)
                SettingRow(stringResource(R.string.settings_cloud_copy_url), null) {
                    CloudLink.connectorUrl(context)?.let { copySensitive(context, "Aurora connector address", it, R.string.settings_cloud_url_copied) }
                }
                SettingRow(stringResource(R.string.settings_cloud_reset), null) { CloudLink.resetPairing(context) }
            }
            SettingRow(stringResource(R.string.settings_logs), stringResource(R.string.settings_logs_desc), onLogs)
            SettingRow(stringResource(R.string.settings_licences), null, onLicences)
            SettingRow(stringResource(R.string.settings_about), null, onAbout)
            SettingRow(stringResource(R.string.settings_version), version, null)
        }
    }
    if (clearing) {
        HomeConfirm(
            text = stringResource(R.string.settings_clear_confirm),
            confirm = stringResource(R.string.settings_clear_cache),
            onDismiss = { clearing = false },
        ) {
            clearing = false
            scope.launch {
                val freed = withContext(Threads.commands) { clearCaches(context) }
                cache = withContext(Threads.commands) { cacheSize(context) }
                onCleared(context.getString(R.string.settings_cleared, size(freed)))
            }
        }
    }
    if (showRelayDialog) {
        RelayAddressDialog(initial = relayAddress, onDismiss = { showRelayDialog = false }) { typed ->
            if (CloudLink.setRelayUrl(context, typed)) {
                relayAddress = CloudLink.relayUrl(context).orEmpty()
                showRelayDialog = false
                if (enableAfterSave && CloudLink.set(context, true)) cloudOn = true
            }
        }
    }
}

/** Every run's log and crash report in the logs folder, newest first. */
private fun runLogs(folder: java.io.File): List<java.io.File> =
    folder.listFiles().orEmpty()
        .filter { it.isFile && it.name.startsWith("concat-") && it.name.endsWith(".log") }
        .sortedByDescending { it.name }

private fun isCrash(file: java.io.File): Boolean = file.name.startsWith("concat-crash-")

/** The part of a file name that identifies the run, such as 20261220-172553. */
private fun runId(file: java.io.File): String =
    file.name.removePrefix("concat-crash-").removePrefix("concat-").removeSuffix(".log")

/** A run's start time as people read it, or the file name when it does not follow the usual pattern. */
private fun runLabel(file: java.io.File): String {
    val match = Regex("""(\d{4})(\d{2})(\d{2})-(\d{2})(\d{2})(\d{2})""").matchEntire(runId(file)) ?: return file.name.removeSuffix(".log")
    val (year, month, day, hour, minute, second) = match.destructured
    return "$day.$month.$year $hour:$minute:$second"
}

/** The last 2 MB of a log, so a long run never loads whole into memory. */
private fun readTail(file: java.io.File): String {
    val length = file.length()
    val start = (length - 2L * 1024L * 1024L).coerceAtLeast(0L)
    return java.io.RandomAccessFile(file, "r").use { input ->
        input.seek(start)
        val bytes = ByteArray((length - start).toInt())
        input.readFully(bytes)
        String(bytes, Charsets.UTF_8)
    }
}

private fun sectionFileName(file: java.io.File, section: LogSection): String =
    "aurora-" + section.name.lowercase().replace('_', '-') + "-" + runId(file) + ".txt"

@Composable
private fun sectionTitle(section: LogSection): String = stringResource(
    when (section) {
        LogSection.EDIT -> R.string.logs_section_edit
        LogSection.CACHE_GPU -> R.string.logs_section_cache
        LogSection.EXPORT -> R.string.logs_section_export
        LogSection.OTHER -> R.string.logs_section_other
    },
)

@Composable
private fun LogsScreen(onBack: () -> Unit) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    // words the callbacks reach from outside composition, read once here
    val cannotRead = stringResource(R.string.logs_error_read)
    val cannotPrepare = stringResource(R.string.logs_error_prepare)
    val cannotShare = stringResource(R.string.logs_error_share)
    val logSaved = stringResource(R.string.logs_saved)
    val cannotSave = stringResource(R.string.logs_error_save)
    val folder = remember { java.io.File(context.filesDir, "engine/logs") }
    var runs by remember { mutableStateOf<List<java.io.File>>(emptyList()) }
    var run by remember { mutableStateOf<java.io.File?>(null) }
    // the redacted text of the open run: per section for a run, or one body for a crash report
    var text by remember { mutableStateOf<Map<LogSection, String>>(emptyMap()) }
    var counts by remember { mutableStateOf<Map<LogSection, Int>>(emptyMap()) }
    var crashBody by remember { mutableStateOf("") }
    var loaded by remember { mutableStateOf(false) }
    var open by remember { mutableStateOf<LogSection?>(null) }
    var pendingName by remember { mutableStateOf<String?>(null) }
    var pendingBody by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var notice by remember { mutableStateOf<String?>(null) }
    // selection mode on the runs list: the runs ticked for deletion, by file name
    var selecting by remember { mutableStateOf(false) }
    var picked by remember { mutableStateOf<Set<String>>(emptySet()) }
    var confirmDelete by remember { mutableStateOf(false) }
    val cannotDelete = stringResource(R.string.logs_error_delete)

    val saveLauncher = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("text/plain")) { uri ->
        val body = pendingBody
        pendingBody = null
        pendingName = null
        if (uri != null && body != null) {
            busy = true
            scope.launch {
                val saved = runCatching {
                    withContext(Threads.commands) {
                        context.contentResolver.openOutputStream(uri, "w")?.bufferedWriter(Charsets.UTF_8)?.use { it.write(body) }
                            ?: error(context.getString(R.string.logs_error_open))
                    }
                }.isSuccess
                notice = if (saved) logSaved else cannotSave
                busy = false
            }
        }
    }

    fun loadRuns() {
        scope.launch {
            runs = withContext(Threads.thumbnails) { runLogs(folder) }
        }
    }

    fun openRun(file: java.io.File) {
        run = file
        open = null
        loaded = false
        scope.launch {
            if (isCrash(file)) {
                crashBody = withContext(Threads.thumbnails) {
                    runCatching { redactLog(readTail(file)) }.getOrElse { cannotRead }
                }
            } else {
                val built = withContext(Threads.thumbnails) {
                    runCatching { LogSections.split(readTail(file)) }.getOrNull()
                }
                if (built == null) {
                    text = emptyMap()
                    counts = emptyMap()
                } else {
                    text = LogSection.values().associateWith { redactLog(LogSections.render(built.getValue(it))) }
                    counts = built.mapValues { it.value.size }
                }
            }
            loaded = true
        }
    }

    fun share(name: String, body: String) {
        busy = true
        scope.launch {
            val file = runCatching {
                withContext(Threads.commands) {
                    val dir = java.io.File(context.cacheDir, "logs-share")
                    check(dir.isDirectory || dir.mkdirs()) { "Could not prepare log sharing." }
                    java.io.File(dir, name).also { it.writeText(body, Charsets.UTF_8) }
                }
            }.getOrElse {
                notice = cannotPrepare
                busy = false
                return@launch
            }
            try {
                val uri = FileProvider.getUriForFile(context, context.packageName + ".files", file)
                val send = Intent(Intent.ACTION_SEND).apply {
                    type = "text/plain"
                    putExtra(Intent.EXTRA_STREAM, uri)
                    putExtra(Intent.EXTRA_SUBJECT, context.getString(R.string.logs_share_subject))
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                }
                context.startActivity(Intent.createChooser(send, context.getString(R.string.logs_share_chooser)))
            } catch (_: Exception) {
                notice = cannotShare
            } finally {
                busy = false
            }
        }
    }

    fun save(name: String, body: String) {
        pendingName = name
        pendingBody = body
        saveLauncher.launch(name)
    }

    /** Deletes the ticked runs from the phone; a crash report goes the same way as a run's log. */
    fun deleteSelected() {
        val targets = runs.filter { it.name in picked }
        confirmDelete = false
        busy = true
        scope.launch {
            val failed = withContext(Threads.commands) { targets.count { !it.delete() } }
            picked = emptySet()
            selecting = false
            notice = if (failed == 0) context.getString(R.string.logs_deleted, targets.size) else cannotDelete
            busy = false
            loadRuns()
        }
    }

    LaunchedEffect(Unit) { loadRuns() }
    val current = run
    val section = open
    val title = when {
        current == null -> stringResource(R.string.logs_title)
        isCrash(current) -> stringResource(R.string.logs_run_crash)
        section == null -> runLabel(current)
        else -> sectionTitle(section)
    }
    val selectLabel = stringResource(if (selecting) R.string.logs_select_cancel else R.string.logs_select)
    val selectToggle: (@Composable () -> Unit)? = if (current == null && runs.isNotEmpty()) {
        val toggle: @Composable () -> Unit = {
            Text(
                selectLabel,
                style = ink(13f, FontWeight.SemiBold, Palette.Accent),
                modifier = Modifier.clickable {
                    selecting = !selecting
                    picked = emptySet()
                }.padding(8.dp),
            )
        }
        toggle
    } else {
        null
    }
    Page(title, onBack = {
        when {
            section != null -> open = null
            current != null -> run = null
            selecting -> {
                selecting = false
                picked = emptySet()
            }
            else -> onBack()
        }
    }, trailing = selectToggle) {
        Column(Modifier.fillMaxSize()) {
            when {
                current == null -> {
                    Text(
                        stringResource(R.string.logs_runs_intro),
                        style = ink(13f, color = Home.Muted),
                        modifier = Modifier.padding(horizontal = 20.dp, vertical = 14.dp),
                    )
                    if (runs.isEmpty()) {
                        Column(Modifier.fillMaxWidth().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                            Text(stringResource(R.string.logs_none), style = ink(16f, FontWeight.SemiBold))
                            Text(stringResource(R.string.logs_none_desc), style = ink(13f, color = Home.Muted))
                        }
                    } else {
                        LazyColumn(Modifier.weight(1f)) {
                            items(runs, key = { it.name }) { file ->
                                Row(
                                    Modifier.fillMaxWidth()
                                        .clickable {
                                            if (selecting) {
                                                picked = if (file.name in picked) picked - file.name else picked + file.name
                                            } else {
                                                openRun(file)
                                            }
                                        }
                                        .padding(horizontal = 20.dp, vertical = 13.dp),
                                    verticalAlignment = Alignment.CenterVertically,
                                ) {
                                    if (selecting) {
                                        Checkbox(checked = file.name in picked, onCheckedChange = null)
                                        Spacer(Modifier.width(8.dp))
                                    }
                                    Column(Modifier.weight(1f)) {
                                        Text(
                                            if (isCrash(file)) stringResource(R.string.logs_run_crash_label, runLabel(file))
                                            else runLabel(file),
                                            style = ink(15f, FontWeight.Medium),
                                        )
                                        Text(size(file.length()), style = ink(12f, color = Home.Muted))
                                    }
                                }
                                Box(Modifier.fillMaxWidth().padding(horizontal = 20.dp).height(1.dp).background(Home.Hairline))
                            }
                        }
                    }
                    if (selecting) {
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Text(
                                stringResource(R.string.logs_select_all),
                                style = ink(13f, FontWeight.SemiBold, Palette.Accent),
                                modifier = Modifier.clickable {
                                    picked = if (picked.size == runs.size) emptySet() else runs.map { it.name }.toSet()
                                }.padding(8.dp),
                            )
                            Spacer(Modifier.weight(1f))
                            Text(
                                stringResource(R.string.logs_delete_count, picked.size),
                                style = ink(13f, FontWeight.SemiBold, if (picked.isEmpty()) Home.Muted else Palette.Danger),
                                modifier = Modifier.clickable(enabled = picked.isNotEmpty()) { confirmDelete = true }.padding(8.dp),
                            )
                        }
                    } else {
                        Text(
                            stringResource(R.string.logs_refresh),
                            style = ink(13f, FontWeight.SemiBold, Palette.Accent),
                            modifier = Modifier.padding(horizontal = 20.dp, vertical = 14.dp).clickable { loadRuns() },
                        )
                    }
                }
                isCrash(current) -> {
                    LogActions(
                        onSave = { save(current.name.removeSuffix(".log") + ".txt", crashBody) },
                        onShare = { share(current.name.removeSuffix(".log") + ".txt", crashBody) },
                    )
                    LogBody(loaded, crashBody, stringResource(R.string.logs_section_empty))
                }
                section == null -> {
                    Text(
                        stringResource(R.string.logs_intro),
                        style = ink(13f, color = Home.Muted),
                        modifier = Modifier.padding(horizontal = 20.dp, vertical = 14.dp),
                    )
                    LogSection.values().forEach { part ->
                        Row(
                            Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 14.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Column(Modifier.weight(1f).clickable { open = part }) {
                                Text(sectionTitle(part), style = ink(15f, FontWeight.Medium))
                                Text(
                                    if (!loaded) stringResource(R.string.logs_loading)
                                    else stringResource(R.string.logs_section_lines, counts[part] ?: 0),
                                    style = ink(12f, color = Home.Muted),
                                )
                            }
                            Text(
                                stringResource(R.string.logs_save_short),
                                style = ink(13f, FontWeight.SemiBold, Palette.Accent),
                                modifier = Modifier.clickable(enabled = loaded) {
                                    save(sectionFileName(current, part), text[part].orEmpty())
                                }.padding(8.dp),
                            )
                        }
                        Box(Modifier.fillMaxWidth().padding(horizontal = 20.dp).height(1.dp).background(Home.Hairline))
                    }
                }
                else -> {
                    LogActions(
                        onSave = { save(sectionFileName(current, section), text[section].orEmpty()) },
                        onShare = { share(sectionFileName(current, section), text[section].orEmpty()) },
                    )
                    LogBody(loaded, text[section].orEmpty(), stringResource(R.string.logs_section_empty))
                }
            }
        }
    }
    if (busy) {
        Box(Modifier.fillMaxSize().background(Color(0x55000000)), contentAlignment = Alignment.Center) {
            CircularProgressIndicator()
        }
    }
    if (confirmDelete) {
        ConfirmDialog(
            text = stringResource(R.string.logs_delete_title, picked.size),
            confirm = stringResource(R.string.logs_delete_confirm),
            destructive = true,
            onDismiss = { confirmDelete = false },
            onConfirm = { deleteSelected() },
        )
    }
    notice?.let { Toast(it) { notice = null } }
}

@Composable
private fun LogActions(onSave: () -> Unit, onShare: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            stringResource(R.string.logs_save_short),
            style = ink(13f, FontWeight.SemiBold, Palette.Accent),
            modifier = Modifier.clickable(onClick = onSave).padding(8.dp),
        )
        Text(
            stringResource(R.string.logs_share_copy),
            style = ink(13f, FontWeight.SemiBold, Palette.Accent),
            modifier = Modifier.clickable(onClick = onShare).padding(8.dp),
        )
    }
    Text(
        stringResource(R.string.logs_privacy_note),
        style = ink(12f, color = Home.Muted),
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
    )
}

@Composable
private fun LogBody(loaded: Boolean, body: String, empty: String) {
    when {
        !loaded -> Text(stringResource(R.string.logs_loading), style = ink(14f, color = Home.Muted), modifier = Modifier.padding(16.dp))
        body.isBlank() -> Text(empty, style = ink(14f, color = Home.Muted), modifier = Modifier.padding(16.dp))
        else -> SelectionContainer {
            Text(
                body,
                style = ink(11f, color = Home.Ink).copy(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace),
                modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
            )
        }
    }
}

private fun appVersion(context: android.content.Context): String =
    runCatching { context.packageManager.getPackageInfo(context.packageName, 0).versionName }.getOrNull() ?: ""

/** The picture kinds whose motion is worth keeping: everything else goes through the crop. */
private val ANIMATED_MIMES = setOf("image/gif", "image/webp")

/** Whether any profile picture, still, animated or video, is on file. */
private fun hasProfileMedia(context: android.content.Context): Boolean =
    listOf("profile.mp4", "profile.img", "profile.jpg").any { java.io.File(context.filesDir, it).exists() }

/** Whether the picked picture actually carries animation; a still GIF is cropped like any photo. */
private suspend fun isAnimatedImage(context: android.content.Context, uri: Uri): Boolean =
    withContext(Dispatchers.IO) {
        runCatching {
            val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                ?: return@runCatching false
            ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(bytes))) is AnimatedImageDrawable
        }.getOrDefault(false)
    }

/**
 * The picked picture, saved as the profile's media: a short video as the raw mp4,
 * an animated GIF or WebP raw so its motion survives, anything else shrunk to a JPEG.
 * Returns the reason it could not be saved, or null when it was.
 */
private suspend fun setProfile(context: android.content.Context, uri: Uri): String? =
    withContext(Dispatchers.IO) {
        runCatching {
            val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                ?: return@runCatching context.getString(R.string.me_error_read)
            val dir = context.filesDir
            val video = java.io.File(dir, "profile.mp4")
            val animated = java.io.File(dir, "profile.img")
            val still = java.io.File(dir, "profile.jpg")
            video.delete(); animated.delete(); still.delete()
            val type = context.contentResolver.getType(uri) ?: ""
            when {
                type.startsWith("video/") -> {
                    if (bytes.size > 30 * 1024 * 1024) return@runCatching context.getString(R.string.me_error_video_too_large)
                    video.outputStream().use { it.write(bytes) }
                }
                bytes.size <= 20 * 1024 * 1024 -> {
                    val decoded = runCatching {
                        ImageDecoder.decodeDrawable(ImageDecoder.createSource(ByteBuffer.wrap(bytes)))
                    }.getOrNull()
                    if (decoded is AnimatedImageDrawable) {
                        animated.outputStream().use { it.write(bytes) }
                    } else if (!saveStill(bytes, still)) {
                        return@runCatching context.getString(R.string.me_error_save)
                    }
                }
                else -> if (!saveStill(bytes, still)) return@runCatching context.getString(R.string.me_error_save)
            }
            null
        }.getOrElse { context.getString(R.string.me_error_save) }
    }

/** The picked photo, shrunk to what a profile circle ever shows, written as a JPEG. */
private fun saveStill(bytes: ByteArray, into: java.io.File): Boolean = runCatching {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
    if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return false
    var sample = 1
    while (bounds.outWidth / (sample * 2) >= 512 && bounds.outHeight / (sample * 2) >= 512) sample *= 2
    val decoded = BitmapFactory.decodeByteArray(
        bytes,
        0,
        bytes.size,
        BitmapFactory.Options().apply { inSampleSize = sample },
    ) ?: return false
    into.outputStream().use { out -> decoded.compress(Bitmap.CompressFormat.JPEG, 90, out) }
    true
}.getOrDefault(false)

/** The profile media of the moment: the video, the animated image, the still, or the placeholder. */
@Composable
private fun ProfileMedia(version: Int, modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val file = remember(version) {
        listOf("profile.mp4", "profile.img", "profile.jpg")
            .map { java.io.File(context.filesDir, it) }
            .firstOrNull { it.exists() }
    }
    // The framing the crop chose, as fractions of the view's side; stills carry
    // their crop in their own pixels, so the defaults leave them as they are.
    val prefs = remember { context.getSharedPreferences("profile", android.content.Context.MODE_PRIVATE) }
    val zoom = remember(version) { prefs.getFloat("framing_zoom", 1f) }
    val across = remember(version) { prefs.getFloat("framing_x", 0f) }
    val down = remember(version) { prefs.getFloat("framing_y", 0f) }
    when {
        file != null && file.extension == "mp4" -> ProfileVideo(file, zoom, across, down, modifier)
        file != null -> ProfileDrawable(file, zoom, across, down, modifier)
        else -> Box(modifier, contentAlignment = Alignment.Center) {
            Glyph(LucideIcons.UserRound, Home.Muted, size = 40.dp, description = stringResource(R.string.me_profile_picture_cd))
        }
    }
}

/** The framing the crop chose is cleared with the media it framed. */
private fun clearFraming(prefs: android.content.SharedPreferences) {
    prefs.edit().remove("framing_zoom").remove("framing_x").remove("framing_y").apply()
}

/** A still or animated picture in the circle; the animation loops for as long as it is shown. */
@Composable
private fun ProfileDrawable(file: java.io.File, zoom: Float, across: Float, down: Float, modifier: Modifier = Modifier) {
    val drawable by produceState<Drawable?>(null, file.path) {
        value = withContext(Dispatchers.IO) {
            runCatching { ImageDecoder.decodeDrawable(ImageDecoder.createSource(file)) }.getOrNull()
        }
    }
    val shown = drawable
    if (shown == null) {
        Box(modifier, contentAlignment = Alignment.Center) {
            Glyph(LucideIcons.UserRound, Home.Muted, size = 40.dp, description = stringResource(R.string.me_profile_picture_cd))
        }
        return
    }
    if (shown is AnimatedImageDrawable) {
        LaunchedEffect(shown) {
            shown.repeatCount = AnimatedImageDrawable.REPEAT_INFINITE
            shown.start()
        }
        DisposableEffect(shown) { onDispose { shown.stop() } }
    }
    AndroidView(
        factory = { context ->
            ImageView(context).apply {
                scaleType = ImageView.ScaleType.CENTER_CROP
                setImageDrawable(shown)
            }
        },
        update = { it.setImageDrawable(shown) },
        // The crop's framing on top of the cover fit: the same zoom about the
        // centre and slide the circle showed, so what was framed is what shows.
        modifier = modifier.graphicsLayer {
            scaleX = zoom
            scaleY = zoom
            translationX = across * size.width
            translationY = down * size.height
        },
    )
}

/** The profile's video, muted and looping, drawn by a [TextureView] over the circle. */
@Composable
private fun ProfileVideo(file: java.io.File, zoom: Float, across: Float, down: Float, modifier: Modifier = Modifier) {
    var videoSize by remember { mutableStateOf<Pair<Int, Int>?>(null) }
    AndroidView(
        factory = { context ->
            TextureView(context).apply {
                surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                    private var player: MediaPlayer? = null
                    override fun onSurfaceTextureAvailable(st: SurfaceTexture, width: Int, height: Int) {
                        val made = MediaPlayer()
                        player = made
                        runCatching {
                            made.setSurface(Surface(st))
                            made.setDataSource(file.absolutePath)
                            made.setVolume(0f, 0f)
                            made.isLooping = true
                            made.setOnVideoSizeChangedListener { _, w, h ->
                                if (w > 0 && h > 0) videoSize = w to h
                            }
                            made.setOnPreparedListener {
                                if (it.videoWidth > 0 && it.videoHeight > 0) videoSize = it.videoWidth to it.videoHeight
                                it.start()
                            }
                            made.prepareAsync()
                        }.onFailure {
                            made.release()
                            player = null
                        }
                    }
                    override fun onSurfaceTextureSizeChanged(st: SurfaceTexture, width: Int, height: Int) {}
                    override fun onSurfaceTextureDestroyed(st: SurfaceTexture): Boolean {
                        player?.release()
                        player = null
                        return true
                    }
                    override fun onSurfaceTextureUpdated(st: SurfaceTexture) {}
                }
            }
        },
        // A texture view stretches the video to the view's shape; the layer
        // undoes that into a cover fit, then lays the crop's framing on top,
        // the same zoom about the centre and slide the circle showed.
        modifier = modifier.graphicsLayer {
            val video = videoSize
            val smaller = video?.let { minOf(it.first, it.second).coerceAtLeast(1).toFloat() }
            if (video != null && smaller != null) {
                scaleX = video.first / smaller * zoom
                scaleY = video.second / smaller * zoom
            } else {
                scaleX = zoom
                scaleY = zoom
            }
            translationX = across * size.width
            translationY = down * size.height
        },
    )
}

/** One settings row: the label, then a value or (when it opens something) a chevron. */
@Composable
private fun SettingRow(label: String, value: String?, onClick: (() -> Unit)?) {
    Column(Modifier.fillMaxWidth().then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier)) {
        Row(Modifier.fillMaxWidth().height(60.dp).padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(label, style = ink(16f), modifier = Modifier.weight(1f))
            if (!value.isNullOrEmpty()) Text(value, style = ink(15f, color = Home.Muted))
            if (onClick != null) Glyph(LucideIcons.ChevronRight, Home.Muted, size = 20.dp)
        }
        Box(Modifier.fillMaxWidth().padding(horizontal = 20.dp).height(1.dp).background(Home.Hairline))
    }
}

/** Puts the MCP access token on the clipboard, flagged so keyboards and previews do not show it. */
private fun copyMcpToken(context: android.content.Context) =
    copySensitive(context, "Aurora MCP token", McpAccess.token(context), R.string.settings_mcp_token_copied)

/** Copies a secret to the clipboard, flagged sensitive so keyboards and previews do not show it. */
private fun copySensitive(context: android.content.Context, label: String, value: String, @androidx.annotation.StringRes copied: Int) {
    val clipboard = context.getSystemService(android.content.ClipboardManager::class.java) ?: return
    val clip = android.content.ClipData.newPlainText(label, value)
    clip.description.extras = android.os.PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
    clipboard.setPrimaryClip(clip)
    // Android 13 and later confirm a copy themselves
    if (android.os.Build.VERSION.SDK_INT < 33) {
        android.widget.Toast.makeText(context, copied, android.widget.Toast.LENGTH_SHORT).show()
    }
}

private fun cloudStatusLabel(status: CloudStatus): Int = when (status) {
    CloudStatus.Connected -> R.string.settings_cloud_status_connected
    CloudStatus.Off, CloudStatus.Connecting -> R.string.settings_cloud_status_connecting
}

@Composable
private fun RelayAddressDialog(initial: String, onDismiss: () -> Unit, onSave: (String) -> Unit) {
    var text by remember { mutableStateOf(initial.removePrefix("https://")) }
    val valid = CloudLink.normalizeRelay(text) != null
    androidx.compose.material3.AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.settings_cloud_relay)) },
        text = {
            Column {
                Text(stringResource(R.string.settings_cloud_relay_dialog_desc))
                androidx.compose.material3.OutlinedTextField(
                    value = text,
                    onValueChange = { text = it },
                    singleLine = true,
                    isError = text.isNotEmpty() && !valid,
                    placeholder = { Text(stringResource(R.string.settings_cloud_relay_hint)) },
                    modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                )
            }
        },
        confirmButton = {
            androidx.compose.material3.TextButton(onClick = { onSave(text) }, enabled = valid) {
                Text(stringResource(R.string.settings_cloud_save))
            }
        },
        dismissButton = {
            androidx.compose.material3.TextButton(onClick = onDismiss) { Text(stringResource(R.string.common_cancel)) }
        },
    )
}

@Composable
private fun SettingSwitchRow(label: String, description: String, checked: Boolean, indented: Boolean = false, onChange: (Boolean) -> Unit) {
    Column(Modifier.fillMaxWidth().clickable { onChange(!checked) }) {
        Row(
            Modifier.fillMaxWidth().padding(start = if (indented) 40.dp else 20.dp, end = 20.dp, top = 10.dp, bottom = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f).padding(end = 12.dp)) {
                Text(label, style = ink(16f))
                Text(description, style = ink(13f, color = Home.Muted))
            }
            androidx.compose.material3.Switch(checked = checked, onCheckedChange = onChange)
        }
        Box(Modifier.fillMaxWidth().padding(horizontal = 20.dp).height(1.dp).background(Home.Hairline))
    }
}

/** A page over the tabs, with a back chevron, a title, and an optional icon at the top right. */
@Composable
private fun Page(title: String, onBack: () -> Unit, trailing: (@Composable () -> Unit)? = null, content: @Composable () -> Unit) {
    androidx.activity.compose.BackHandler(onBack = onBack)
    Column(Modifier.fillMaxSize().background(Home.Background).statusBarsPadding().navigationBarsPadding()) {
        Box(Modifier.fillMaxWidth().height(50.dp), contentAlignment = Alignment.Center) {
            Text(title, style = ink(17f, FontWeight.SemiBold))
            Box(Modifier.align(Alignment.CenterStart).padding(start = 4.dp).size(44.dp).clickable(onClick = onBack), contentAlignment = Alignment.Center) {
                Glyph(LucideIcons.ChevronLeft, Home.Ink, size = 24.dp, description = stringResource(R.string.common_back_cd))
            }
            trailing?.let { icon ->
                Box(Modifier.align(Alignment.CenterEnd).padding(end = 4.dp)) { icon() }
            }
        }
        content()
    }
}

/** Where the app's source lives. */
private const val SOURCE_URL = "https://github.com/revan44555/Aurora"

/** What Aurora is, where it came from, and that it is nobody else's app. */
@Composable
private fun AboutScreen(onBack: () -> Unit) {
    val context = LocalContext.current
    val version = remember { appVersion(context) }
    Page(stringResource(R.string.about_title), onBack) {
        Column(Modifier.fillMaxWidth().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Spacer(Modifier.height(24.dp))
            Text("Aurora", style = ink(26f, FontWeight.Bold))
            Spacer(Modifier.height(6.dp))
            Text(stringResource(R.string.about_version, version), style = ink(13f, color = Home.Muted))
            Spacer(Modifier.height(28.dp))
            Text(
                stringResource(R.string.about_blurb),
                style = ink(13f, color = Home.Muted).copy(textAlign = androidx.compose.ui.text.style.TextAlign.Center),
            )
            Spacer(Modifier.height(16.dp))
            Text(
                stringResource(R.string.about_disclaimer),
                style = ink(13f, color = Home.Muted).copy(textAlign = androidx.compose.ui.text.style.TextAlign.Center),
            )
            Spacer(Modifier.height(28.dp))
            // the source, as the licence asks of every copy handed on
            Text(stringResource(R.string.about_source_code), style = ink(13f, color = Home.Muted))
            Spacer(Modifier.height(4.dp))
            Text(
                SOURCE_URL.removePrefix("https://"),
                style = ink(14f, FontWeight.SemiBold).copy(textDecoration = androidx.compose.ui.text.style.TextDecoration.Underline),
                modifier = Modifier.clickable {
                    runCatching { context.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(SOURCE_URL))) }
                }.padding(8.dp),
            )
        }
    }
}

/** How much the engine could make again if it were deleted (see [clearCaches]). */
private fun cacheSize(context: android.content.Context): Long {
    fun sizeOf(f: java.io.File): Long = if (f.isDirectory) f.listFiles().orEmpty().sumOf { sizeOf(it) } else f.length()
    val app = context.cacheDir.listFiles().orEmpty().filter { it.name != "exports" }.sumOf { sizeOf(it) }
    val projects = java.io.File(context.filesDir, "projects").listFiles().orEmpty().sumOf { p ->
        java.io.File(p, "cache").listFiles().orEmpty().filterNot(::kept).sumOf(::sizeOf)
    }
    return app + projects
}

/** A file in a project's cache that a clip shows instead of its media (a reversed, enhanced or steadied copy): never cleared. */
private fun kept(f: java.io.File): Boolean = listOf("reverse-", "enhance-", "stabilize-").any { f.name.startsWith(it) } && !f.name.contains(".part.")

/** Deletes what the engine can make again: the app's cache and each project's cache folder. */
private fun clearCaches(context: android.content.Context): Long {
    fun sizeOf(f: java.io.File): Long = if (f.isDirectory) f.listFiles().orEmpty().sumOf { sizeOf(it) } else f.length()
    var freed = 0L
    context.cacheDir.listFiles().orEmpty().filter { it.name != "exports" }.forEach { freed += sizeOf(it); it.deleteRecursively() }
    java.io.File(context.filesDir, "projects").listFiles().orEmpty().forEach { p ->
        java.io.File(p, "cache").listFiles().orEmpty().filterNot(::kept).forEach { freed += sizeOf(it); it.deleteRecursively() }
    }
    return freed
}

/** The licences the app ships with, one after another. */
@Composable
private fun LicencesScreen(onBack: () -> Unit) {
    val context = LocalContext.current
    val files = listOf(
        "NOTICE.md" to R.string.licences_capcraft,
        "LICENSE.txt" to R.string.licences_agpl,
        "THIRD_PARTY_NOTICES.md" to R.string.licences_engine_notices,
        "LICENSE-lucide.txt" to R.string.licences_lucide,
        "LICENSE-material-symbols.txt" to R.string.licences_material,
    )
    var open by remember { mutableStateOf<String?>(null) }
    Page(
        files.firstOrNull { it.first == open }?.second?.let { stringResource(it) } ?: stringResource(R.string.licences_title),
        onBack = { if (open != null) open = null else onBack() },
    ) {
        val file = open
        if (file == null) {
            files.forEach { (name, title) ->
                SettingRow(stringResource(title), null) { open = name }
            }
        } else {
            val text = remember(file) {
                runCatching { context.assets.open("licences/$file").bufferedReader().readText() }.getOrDefault("")
            }
            androidx.compose.foundation.text.selection.SelectionContainer {
                Text(
                    text,
                    style = ink(12f).copy(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace),
                    modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
                )
            }
        }
    }
}

// ── Sheets and dialogs ──

/** A dimmed backdrop that closes what sits on it when tapped. */
@Composable
private fun Scrim(onDismiss: () -> Unit, alignment: Alignment, content: @Composable () -> Unit) {
    androidx.activity.compose.BackHandler(onBack = onDismiss)
    Box(
        Modifier.fillMaxSize().background(Color(0x66000000)).clickable(
            interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() },
            indication = null,
            onClick = onDismiss,
        ),
        contentAlignment = alignment,
    ) {
        Box(Modifier.clickable(interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }, indication = null) {}) {
            content()
        }
    }
}

/** How long ago a project was changed, briefly, in the reader's own words. */
@Composable
private fun ago(ms: Long): String {
    val minutes = ((System.currentTimeMillis() - ms) / 60_000).toInt()
    return when {
        minutes < 1 -> stringResource(R.string.time_now)
        minutes < 60 -> stringResource(R.string.time_min_ago, minutes)
        minutes < 60 * 24 -> stringResource(R.string.time_hour_ago, minutes / 60)
        minutes < 60 * 24 * 30 -> stringResource(R.string.time_day_ago, minutes / (60 * 24))
        else -> stamp(ms).substringBefore(' ')
    }
}

/** A trashed project's menu: put it back, or delete it for good. */
@Composable
private fun TrashSheet(p: ProjectSummary, onDismiss: () -> Unit, onRestore: () -> Unit, onDelete: () -> Unit) {
    val cover = rememberCover(p)
    Scrim(onDismiss, Alignment.BottomCenter) {
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)).background(Home.Sheet)
                .navigationBarsPadding().padding(bottom = 12.dp),
        ) {
            Box(Modifier.align(Alignment.CenterHorizontally).padding(vertical = 8.dp).size(36.dp, 4.dp).clip(RoundedCornerShape(2.dp)).background(Home.Grabber))
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(46.dp).clip(RoundedCornerShape(6.dp)).background(Home.Tile)) {
                    cover?.let { Image(it.asImageBitmap(), contentDescription = null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize()) }
                }
                Spacer(Modifier.width(12.dp))
                Column {
                    Text(p.name.ifBlank { stringResource(R.string.projects_untitled) }, style = ink(15f, FontWeight.Medium), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Spacer(Modifier.height(2.dp))
                    Text(size(p.sizeBytes), style = ink(12f, color = Home.Muted))
                }
            }
            Box(Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 4.dp).height(1.dp).background(Home.Hairline))
            SheetRow(LucideIcons.RotateCcw, stringResource(R.string.trash_restore), onRestore)
            SheetRow(LucideIcons.Trash2, stringResource(R.string.trash_delete_forever), onDelete)
        }
    }
}

/** A project's menu: its cover and name at the top, then one row an action. */
@Composable
private fun ProjectSheet(p: ProjectSummary, onDismiss: () -> Unit, onRename: () -> Unit, onDuplicate: () -> Unit, onDelete: () -> Unit) {
    val cover = rememberCover(p)
    Scrim(onDismiss, Alignment.BottomCenter) {
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)).background(Home.Sheet)
                .navigationBarsPadding().padding(bottom = 12.dp),
        ) {
            Box(Modifier.align(Alignment.CenterHorizontally).padding(vertical = 8.dp).size(36.dp, 4.dp).clip(RoundedCornerShape(2.dp)).background(Home.Grabber))
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.size(46.dp).clip(RoundedCornerShape(6.dp)).background(Home.Tile)) {
                    cover?.let { Image(it.asImageBitmap(), contentDescription = null, contentScale = ContentScale.Crop, modifier = Modifier.fillMaxSize()) }
                }
                Spacer(Modifier.width(12.dp))
                Column {
                    Text(p.name.ifBlank { stringResource(R.string.projects_untitled) }, style = ink(15f, FontWeight.Medium), maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Spacer(Modifier.height(2.dp))
                    Text("${size(p.sizeBytes)} · ${stringResource(R.string.projects_updated, ago(p.modifiedMs))}", style = ink(12f, color = Home.Muted))
                }
            }
            Box(Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 4.dp).height(1.dp).background(Home.Hairline))
            SheetRow(LucideIcons.Pencil, stringResource(R.string.rename_title), onRename)
            SheetRow(LucideIcons.Copy, stringResource(R.string.sheet_duplicate), onDuplicate)
            SheetRow(LucideIcons.Trash2, stringResource(R.string.common_delete), onDelete)
        }
    }
}

@Composable
private fun SheetRow(icon: ImageVector, label: String, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().height(54.dp).clickable(onClick = onClick).padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
        Glyph(icon, Home.Ink, size = 22.dp)
        Spacer(Modifier.width(14.dp))
        Text(label, style = ink(16f))
    }
}

/** Renaming, in a sheet over the keyboard: the name to change and a Confirm button. */
@Composable
private fun RenameSheet(current: String, title: String = stringResource(R.string.rename_title), onDismiss: () -> Unit, onDone: (String) -> Unit) {
    var text by remember { mutableStateOf(androidx.compose.ui.text.input.TextFieldValue(current, androidx.compose.ui.text.TextRange(current.length))) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { runCatching { focus.requestFocus() } }
    Scrim(onDismiss, Alignment.BottomCenter) {
        Column(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)).background(Home.Sheet)
                .navigationBarsPadding().imePadding().padding(horizontal = 16.dp).padding(bottom = 12.dp),
        ) {
            Box(Modifier.fillMaxWidth().height(50.dp), contentAlignment = Alignment.Center) {
                Text(title, style = ink(16f, FontWeight.Bold))
                Box(Modifier.align(Alignment.CenterEnd).size(40.dp).clickable(onClick = onDismiss), contentAlignment = Alignment.CenterEnd) {
                    Glyph(LucideIcons.X, Home.Ink, size = 22.dp, description = stringResource(R.string.common_close_cd))
                }
            }
            Row(
                Modifier.fillMaxWidth().height(46.dp).clip(RoundedCornerShape(6.dp)).background(Home.Field).padding(start = 14.dp, end = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                BasicTextField(
                    value = text,
                    onValueChange = { text = it.copy(text = it.text.take(50)) },
                    singleLine = true,
                    textStyle = ink(15f),
                    cursorBrush = SolidColor(Palette.Accent),
                    modifier = Modifier.weight(1f).focusRequester(focus),
                )
                if (text.text.isNotEmpty()) {
                    Box(Modifier.size(34.dp).clickable { text = androidx.compose.ui.text.input.TextFieldValue("") }, contentAlignment = Alignment.Center) {
                        Box(Modifier.size(18.dp).clip(RoundedCornerShape(9.dp)).background(Home.Ring), contentAlignment = Alignment.Center) {
                            Glyph(LucideIcons.X, Color.White, size = 12.dp)
                        }
                    }
                }
            }
            Spacer(Modifier.height(18.dp))
            val ok = text.text.isNotBlank()
            Box(
                Modifier.fillMaxWidth().height(46.dp).clip(RoundedCornerShape(6.dp))
                    .background(if (ok) Palette.Accent else Palette.Accent.copy(alpha = 0.4f))
                    .clickable(enabled = ok) { onDone(text.text.trim()) },
                contentAlignment = Alignment.Center,
            ) { Text(stringResource(R.string.rename_confirm), style = ink(15f, FontWeight.Medium, Color.White)) }
        }
    }
}

/** A question in a card: Cancel, or the action. */
@Composable
private fun HomeConfirm(text: String, confirm: String, onDismiss: () -> Unit, onConfirm: () -> Unit) {
    Scrim(onDismiss, Alignment.Center) {
        Column(
            Modifier.padding(horizontal = 40.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(Home.Sheet).padding(20.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(text, style = ink(16f).copy(textAlign = androidx.compose.ui.text.style.TextAlign.Center))
            Spacer(Modifier.height(20.dp))
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Box(
                    Modifier.weight(1f).height(44.dp).clip(RoundedCornerShape(6.dp)).background(Home.Field).clickable(onClick = onDismiss),
                    contentAlignment = Alignment.Center,
                ) { Text(stringResource(R.string.common_cancel), style = ink(15f, FontWeight.Medium)) }
                Box(
                    Modifier.weight(1f).height(44.dp).clip(RoundedCornerShape(6.dp)).background(Palette.Accent).clickable(onClick = onConfirm),
                    contentAlignment = Alignment.Center,
                ) { Text(confirm, style = ink(15f, FontWeight.Medium, Color.White)) }
            }
        }
    }
}
