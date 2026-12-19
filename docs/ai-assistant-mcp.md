# AI assistant access over USB (MCP)

Me > Settings > **MCP server (USB)** starts a small [MCP](https://modelcontextprotocol.io) server inside
Aurora. It is **off by default**, answers on `127.0.0.1:8765` only, and needs an access token. It offers
the tools in [What an AI assistant can do in Aurora](ai-tools.md): reading tools always (project
timelines, video frames, logs) and editing tools only if you also switch on **Let AI edit projects**.

It runs in Aurora's own process, so **keep Aurora open** while you use it.

## Connect from a computer

1. Turn the switch on, then tap **Copy MCP access token**.
2. Connect the phone with USB debugging on, then forward the port:
   `adb forward tcp:8765 tcp:8765`
3. Add the server to an MCP client that supports Streamable HTTP and custom headers. For Claude Code:

   ```
   claude mcp add --transport http aurora http://127.0.0.1:8765/mcp --header "Authorization: Bearer <token>"
   ```

Any other client works the same way: URL `http://127.0.0.1:8765/mcp`, header `Authorization: Bearer <token>`.

## Security notes

- Other apps on the same phone can reach `127.0.0.1:8765`, which is why every request must carry the token.
- The token is kept in Aurora's private storage and copied to the clipboard marked as sensitive. Anyone
  holding it can read your projects, video frames and logs while the switch is on (and change projects
  if **Let AI edit projects** is on too), so treat it like a password.
- Turning the switch off stops the server at once.

No computer? The optional [cloud link](cloud-link.md) lets Claude's custom connectors reach Aurora through a relay you host.
