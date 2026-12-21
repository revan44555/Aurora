# What an AI assistant can do in Aurora

Two optional doors lead to the same set of tools: the [USB server](ai-assistant-mcp.md) and the
[cloud link](cloud-link.md). Both are **off by default**. Times are in seconds, ids come from
`list_projects` and `get_project`.

## Two permissions

| Switch (Me → Settings) | What it unlocks |
|---|---|
| **MCP server (USB)** or **Cloud link** | Opens a door. Without a door nothing can reach Aurora. Reading tools work |
| **Let AI edit projects** | Lets the *editing* tools change projects. Off by default: until then each editing tool answers with a refusal |

## Reading tools (always available through an open door)

| Tool | What it does |
|---|---|
| `get_app_info` | Aurora and engine versions, Android version, whether the editor is open, whether editing is allowed |
| `list_projects` | Projects, newest edit first, with the `id` every other tool takes |
| `get_project` | A project's timeline: canvas, length, every track and clip (id, kind, start, length, speed, volume, text, effects) |
| `get_frame` | **A picture of the video at a moment**, so the assistant can look at it (JPEG, up to 1024 px) |
| `get_logs` | The end of Aurora's own log, or the newest crash report, with private paths and credentials removed |
| `list_backups` | The automatic backups of a project |

## Editing tools (need "Let AI edit projects")

| Tool | What it does |
|---|---|
| `create_project`, `rename_project`, `duplicate_project` | A new empty project, a new title, a full copy (media included) |
| `add_text` | A text clip with Aurora's default look; returns the clip id |
| `split_clip`, `trim_clip`, `cut_range`, `delete_clips` | Cut a clip in two, take time off its start or end, ripple-delete a stretch, remove clips |
| `reorder_clip`, `duplicate_clip` | Change the order on the main track, copy a clip |
| `set_clip_speed`, `set_clip_audio` | Speed 0.1 to 8; volume 0 to 4, mute, fade in and out |
| `set_clip_look` | Opacity 0 to 1, mirror left to right or top to bottom, blend mode (14 names, "normal" by default) |
| `set_clip_transform` | Scale 0.05 to 8 (1 is original; above 1 zooms in to fill the frame), offset across and down -3 to 3 in frame widths and heights (0 is centre), rotation -360 to 360 degrees (kept between -180 and 180); a property with keyframes is refused, since its keys would override the change |
| `set_clip_crop` | Trim each edge by a fraction 0 to 0.9; left plus right and top plus bottom at most 0.9; edges left out count as 0 so the call replaces the whole crop; all four at 0 removes it |
| `set_text_style` | A text clip's size as a percent of the frame height, 1 to 100 (default 9), colour (#rrggbb), bold, italic, underline and alignment; the rest of its style is kept |
| `undo`, `redo` | Step through the changes made in the current session |
| `restore_backup` | Put a backup back (the current state is backed up first) |

`get_project` now also shows each clip's `look` (opacity, mirroring, blend) and, for text, its `textStyle`.

Not offered yet: adding media (a connector cannot send files to the phone, so a video is added in
Aurora itself), mask, effects (brightness and similar; the engine has no such fields yet),
transitions, captions and export.

## How changes are kept safe

- **The editor must be closed.** The engine has one playback state for the whole app, so an
  assistant never works while Aurora's editor is open; it is told to ask you to go back to Home.
- **A backup comes first.** Before the first change in each session the project's small document
  (`concat.json`) is copied into the project's `ai-backups` folder; the newest ten are kept. Media is
  not copied, so a backup costs almost nothing. `list_backups` and `restore_backup` bring one back.
- **Every change is saved at once.** A session stays open for about two minutes after the last
  change so a run of edits and `undo` share it; after that, use `restore_backup`.
- **Nothing is deleted outright.** There is no tool that deletes a project or media.
- **Inputs are checked.** Times, speeds, volumes and counts are range-checked before the engine
  sees them, and engine errors are cleaned of private paths before they are shown.

## What leaves the phone

Whatever a tool returns goes to the assistant: project names and timelines, **pictures of your
video frames**, log excerpts, and the result of each edit. Through the USB server that is your
computer; through the cloud link it also passes through your relay (in memory, never stored) and
Claude. Videos and project files themselves are never sent.

## Verification status

| Check | State |
|---|---|
| Argument parsing, project lookup, backups, log reading and redaction, tool list limits | 12 JVM unit tests, passing |
| The tools' Kotlin against the engine's generated API | Type-checked against stubs written from the engine's Rust definitions; the real build is in CI |
| Relay, including pictures | 20 tests, passing |
| Each editing tool on a real project, `get_frame` on a phone, the R8 release build | Not tried yet |
