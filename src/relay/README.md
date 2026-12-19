# Aurora relay

A small server for Aurora's **optional** [cloud link](../../docs/cloud-link.md). It lets Claude's
custom connector, which reaches servers from Anthropic's cloud over HTTPS, talk to Aurora on your
phone, which cannot be reached from the internet. The phone connects **out** to the relay; the
relay passes Claude's tool calls down that connection and the answers back.

It keeps no files and no database. Everything it knows is in memory and is gone on restart.

```
Claude ──HTTPS POST /mcp/<connectorKey>──▶ relay ◀──WebSocket /device/<connectorKey>── Aurora
```

## Deploy on Render

1. Fork or copy this repository to your own GitHub account.
2. In Render: **New → Blueprint**, choose the repository. Render reads [`render.yaml`](../../render.yaml)
   (service `aurora-relay`, folder `src/relay`).
3. When it is live, note the address, for example `https://aurora-relay.onrender.com`.
4. In Aurora, open **Me → Settings → Cloud link** and enter that address.

Without a Blueprint: **New → Web Service**, root directory `src/relay`, build command
`npm ci --omit=dev`, start command `node server.js`, health check path `/healthz`.

Render sets `PORT` itself. There is nothing else to configure and no secret to enter: the phone
makes the secrets.

### Free or paid

Render's free web services spin down after 15 minutes with no incoming HTTP request or incoming
WebSocket message, and take about a minute to start again. Aurora sends a small keep-alive message
every five minutes while it is connected, so the relay stays awake as long as Aurora is open. A
free instance also uses your monthly free hours. If the relay must answer at any time, or you want
no cold start at all, use a paid plan. (Render's current terms are on render.com; check them.)

## What it exposes

| Path | Who | Purpose |
|---|---|---|
| `GET /healthz` | Render | Health check, always `ok` |
| `POST /mcp/<connectorKey>` | Claude | MCP over Streamable HTTP, plain JSON replies. `initialize`, `ping`, `tools/list`, `tools/call` |
| `GET /device/<connectorKey>` (WebSocket) | Aurora | The phone's connection, with `Authorization: Bearer <deviceKey>` |

Both keys are 64 lowercase hex characters made by the phone. Anything else is a 404.

### Phone messages (JSON text frames)

| Direction | Message |
|---|---|
| phone → relay | `{"type":"hello","version":1,"tools":[{name,description,inputSchema,annotations?}]}` after connecting |
| relay → phone | `{"type":"call","id":"…","tool":"list_projects","arguments":{…}}` |
| phone → relay | `{"type":"result","id":"…","isError":false,"content":[{"type":"text","text":"…"}]}` |
| phone → relay | `{"type":"ping"}` every five minutes: counts as traffic, nothing else |

## Safety limits

- Two secrets: the **connector key** (in Claude's address) and the **device key** (the phone's
  login). The first phone to connect with a connector key claims it with its device key; later
  connections must present the same device key (compared in constant time). The claim lives in
  memory, so after a restart the first phone to reconnect claims it again.
- Requests over 64 KB, phone frames over 256 KB, and more than 60 requests in 10 seconds per
  connector key are refused. A call the phone does not answer in 30 seconds fails.
- The phone's tool list and answers are checked for shape and size before Claude sees them: up to 32
  tools, 8,000 characters of schema each, text answers of up to 100,000 characters, and JPEG or PNG
  pictures of up to 200,000 base64 characters.
- Logs hold a short, one-way tag of the connector key, never the key, the address or any content.
- Whoever has the connector address can call the phone's tools while it is connected. In Aurora,
  **Reset pairing** makes a new address and the old one stops working at once.

## Run and test locally

```
cd src/relay
npm ci
npm test            # 20 tests, no network needed
PORT=8080 npm start
```

Node 20 or later. The one dependency is [`ws`](https://github.com/websockets/ws).
