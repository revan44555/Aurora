# Cloud link (optional)

**Status: beta.** The relay is tested (20 automated tests). The Android side compiles and passes its unit tests in
CI, but its release (R8) build is still being confirmed and nothing here has been tried on a phone
or against a real Claude connector yet. See [Verification status](#verification-status).

Aurora is a local app: editing, projects, export and everything else stay on the phone. The cloud
link is the one **optional** feature that needs the internet. It is **off by default**, it only
dials out to an address you type in, and nothing changes for anyone who never switches it on.

## Why it exists

Claude's custom connectors connect from Anthropic's cloud to a public HTTPS address; they cannot
reach a phone, and a connector cannot be pointed at `127.0.0.1` on your device. (For a computer on
USB, see [AI assistant access over USB](ai-assistant-mcp.md).) The cloud link adds a small
**relay** that you host yourself. The phone connects out to it, and Claude talks to the relay:

```
Claude ──HTTPS──▶ your relay (Render) ◀──outgoing WebSocket── Aurora on the phone
```

## What leaves the phone

Only what a tool returns when Claude calls it (see [the tools](ai-tools.md)): project names and
timelines, **pictures of video frames** when Claude asks to look, log excerpts with private paths
removed, and the result of each edit. It passes through your relay (in memory, never stored) and
Claude sees it. Videos and project files themselves never leave the phone. Aurora talks to no
server but the relay address you typed in, and sends no analytics.

## Set it up

1. **Deploy the relay** on Render from your own copy of this repository. See
   [`src/relay/README.md`](../src/relay/README.md); it takes a few minutes and no configuration.
2. In Aurora, open **Me → Settings → Cloud link**, enter the relay address, and switch it on.
   **Status** should say Connected.
3. Tap **Copy connector address for Claude**.
4. In Claude, open **Customize → Connectors → Add custom connector**, paste the address, leave any
   OAuth fields empty and add it. (On Team and Enterprise plans an Owner adds custom connectors
   for the organization.)
5. Ask Claude to list your Aurora projects.

## Keep in mind

- **Keep Aurora open.** The link lives inside the app's process. If Android puts Aurora to sleep,
  Claude is told Aurora is not connected. A foreground service is planned (see below).
- **The connector address is a secret.** Anyone holding it can read your projects, frames and logs
  while the phone is connected (and change projects if **Let AI edit projects** is on).
  **Reset pairing** makes a new address and kills the old one.
- **Editing is a separate switch, off by default:** Me → Settings → **Let AI edit projects**, shown right under
  **Cloud link** (optional, needs internet). It stays visible without the cloud link so USB users can still use it. Edits
  are backed up first, and no tool deletes a project or media. Details in [the tools](ai-tools.md).
- **Redeploy the relay after updating Aurora.** Older relays do not pass pictures on.

## Design

| Piece | Choice and reason |
|---|---|
| Direction | The phone dials out, so no port, tunnel or public IP is needed on the phone |
| Claude ↔ relay | MCP over Streamable HTTP with plain JSON replies; the relay needs no session state |
| Phone ↔ relay | One WebSocket (OkHttp on the phone, `ws` on the relay), four small JSON messages |
| Secrets | `connectorKey` in Claude's address, `deviceKey` as the phone's login; both made on the phone, 32 random bytes each |
| Storage | None on the relay. On the phone: a switch, the relay address and the two secrets, in private storage |
| Tools | The phone answers only tools in its own list, whatever the relay asks; editing tools also need the "Let AI edit projects" switch |
| Same code, two doors | The USB server and the cloud link share one tool list and one implementation |

## Roadmap

1. **Built:** relay, cloud link while Aurora is open, settings.
2. **Built:** reading tools (timeline, frames, logs) and editing tools behind a switch, with backups.
3. **Next:** a foreground service with a visible notification, so the link survives Aurora being
   in the background.
4. **Then:** export from the link, effects, transitions and captions, and adding media.
5. **Maybe:** OAuth on the relay, so the address is not itself the secret.

## Verification status

| Check | State |
|---|---|
| Relay: 20 tests (handshake, forwarding, pictures, timeouts, keys, limits) | Passing locally |
| Relay tests in CI (`Verify` → `Relay tests`) | Runs on pushes that touch `src/relay` |
| Kotlin compiles; Android unit tests | Compiled and passed in the Release workflow (run on `4d32da1`) |
| R8 release build with Ktor, the MCP SDK and OkHttp | First run stopped on one missing class, `com.sun.nio.file.SensitivityWatchEventModifier` (Ktor's dev-mode file watcher); fixed with a `-dontwarn` rule, needs another Release run to confirm |
| On a real phone, and against a real Claude custom connector | Not tried |
