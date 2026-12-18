# Cloud link (optional)

**Status: beta.** The relay is tested (18 automated tests). The Android side compiles and passes its unit tests in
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

Only what a tool returns when Claude calls it. Today there is one read-only tool, `list_projects`:
each project's name, length in seconds and time of last change. It passes through your relay (in
memory, never stored) and Claude sees it. Videos, photos and project files never leave the phone.
Aurora talks to no server but the relay address you typed in, and sends no analytics.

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
- **The connector address is a secret.** Anyone holding it can list your project names while the
  phone is connected. **Reset pairing** makes a new address and kills the old one.
- It is read-only. No tool edits, exports or deletes anything.

## Design

| Piece | Choice and reason |
|---|---|
| Direction | The phone dials out, so no port, tunnel or public IP is needed on the phone |
| Claude ↔ relay | MCP over Streamable HTTP with plain JSON replies; the relay needs no session state |
| Phone ↔ relay | One WebSocket (OkHttp on the phone, `ws` on the relay), four small JSON messages |
| Secrets | `connectorKey` in Claude's address, `deviceKey` as the phone's login; both made on the phone, 32 random bytes each |
| Storage | None on the relay. On the phone: a switch, the relay address and the two secrets, in private storage |
| Tool allow-list | The phone answers only tools it knows (`list_projects`), whatever the relay asks |
| Same code, two doors | The USB server and the cloud link share one tool implementation |

## Roadmap

1. **Built (this batch):** relay, cloud link while Aurora is open, one read-only tool, settings.
2. **Next:** a foreground service with a visible notification, so the link survives Aurora
   being in the background.
3. **Then:** tools that act on a project. Each needs editor state exposed to the link and, for
   anything that changes or exports, a confirmation inside the app.
4. **Maybe:** OAuth on the relay, so the address is not itself the secret.

## Verification status

| Check | State |
|---|---|
| Relay: 18 tests (handshake, forwarding, timeouts, keys, limits) | Passing locally |
| Relay tests in CI (`Verify` → `Relay tests`) | Runs on pushes that touch `src/relay` |
| Kotlin compiles; Android unit tests | Compiled and passed in the Release workflow (run on `4d32da1`) |
| R8 release build with Ktor, the MCP SDK and OkHttp | First run stopped on one missing class, `com.sun.nio.file.SensitivityWatchEventModifier` (Ktor's dev-mode file watcher); fixed with a `-dontwarn` rule, needs another Release run to confirm |
| On a real phone, and against a real Claude custom connector | Not tried |
