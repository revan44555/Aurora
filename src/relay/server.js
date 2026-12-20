// Aurora relay: lets a Claude custom connector (a remote MCP server on the internet) reach the
// Aurora app on a phone. The phone connects OUT to this relay over a WebSocket; Claude speaks MCP
// over HTTPS to /mcp/<connectorKey>. The relay keeps no files and no database: everything it knows
// lives in memory and is gone when it restarts.
//
// Two secrets, both made by the phone (32 random bytes as 64 hex characters):
//   connectorKey  in the address given to Claude. Whoever has it can call the phone's tools.
//   deviceKey     sent by the phone as `Authorization: Bearer ...`. Whoever holds it is the phone.
// The first phone to connect with a connectorKey claims it with its deviceKey; any later
// connection for that connectorKey must present the same deviceKey.

import crypto from 'node:crypto';
import http from 'node:http';
import { pathToFileURL } from 'node:url';
import { WebSocketServer } from 'ws';

const PROTOCOL_VERSIONS = ['2025-06-18', '2025-03-26', '2024-11-05'];
const KEY = /^[0-9a-f]{64}$/;
const MAX_BODY_BYTES = 64 * 1024; // one MCP request from Claude
const MAX_FRAME_BYTES = 256 * 1024; // one message from the phone
const MAX_DEVICES = 1000;
const MAX_BATCH = 20; // messages answered from one JSON-RPC batch
const MAX_TOOLS = 32;
const MAX_SCHEMA_CHARS = 8_000; // one tool's input schema, as JSON
const MAX_TOOL_LIST_CHARS = 128_000; // every schema of one phone's tool list, together
const MAX_SOCKETS_PER_IP = 20; // phone sockets open at once from one address
const MAX_IMAGE_CHARS = 200_000; // one picture's base64 text
const IMAGE_TYPES = new Set(['image/jpeg', 'image/png']);
const BASE64 = /^[A-Za-z0-9+/]+={0,2}$/;
const HEARTBEAT_MS = 25_000;
const RATE_WINDOW_MS = 10_000;
const RATE_LIMIT = 60; // requests per window, per connectorKey

// What Claude is shown before (or without) a phone connected, so adding the connector works even
// while the phone is off. A connected phone replaces it with its own list.
const DEFAULT_TOOLS = [
  {
    name: 'list_projects',
    description:
      'Lists the video projects saved in Aurora, most recently edited first. ' +
      'Each has a name, a length in seconds and the time it last changed. Read-only.',
    inputSchema: {
      type: 'object',
      properties: {
        limit: { type: 'integer', description: 'How many projects to return, 1 to 50. Omit or pass 0 for 10.' },
      },
    },
    annotations: { readOnlyHint: true, openWorldHint: false },
  },
];

const NOT_CONNECTED =
  'Aurora is not connected. Open Aurora on the phone and check that Cloud link is switched on in Me > Settings.';

const sha256 = (text) => crypto.createHash('sha256').update(text).digest();
const tag = (connectorKey) => sha256(connectorKey).toString('hex').slice(0, 6); // for logs; never the key

function sanitizeTools(tools) {
  if (!Array.isArray(tools) || tools.length === 0 || tools.length > MAX_TOOLS) return null;
  const clean = [];
  let listChars = 0;
  for (const tool of tools) {
    if (!tool || typeof tool.name !== 'string' || !/^[A-Za-z0-9_-]{1,64}$/.test(tool.name)) return null;
    const schema =
      tool.inputSchema && typeof tool.inputSchema === 'object' && !Array.isArray(tool.inputSchema)
        ? tool.inputSchema
        : { type: 'object' };
    let schemaText;
    try {
      schemaText = JSON.stringify(schema);
    } catch {
      return null; // too deeply nested to serialize: refuse the whole list
    }
    if (schemaText.length > MAX_SCHEMA_CHARS) return null;
    listChars += schemaText.length;
    if (listChars > MAX_TOOL_LIST_CHARS) return null;
    const entry = {
      name: tool.name,
      description: typeof tool.description === 'string' ? tool.description.slice(0, 2000) : '',
      inputSchema: schema,
    };
    if (tool.annotations && typeof tool.annotations === 'object' && !Array.isArray(tool.annotations)) {
      entry.annotations = tool.annotations;
    }
    clean.push(entry);
  }
  return clean;
}

function sanitizeContent(content) {
  if (!Array.isArray(content) || content.length === 0 || content.length > 20) return null;
  const clean = [];
  for (const item of content) {
    if (item?.type === 'text' && typeof item.text === 'string' && item.text.length <= 100_000) {
      clean.push({ type: 'text', text: item.text });
    } else if (
      item?.type === 'image' &&
      IMAGE_TYPES.has(item.mimeType) &&
      typeof item.data === 'string' &&
      item.data.length > 0 &&
      item.data.length <= MAX_IMAGE_CHARS &&
      BASE64.test(item.data)
    ) {
      clean.push({ type: 'image', data: item.data, mimeType: item.mimeType });
    } else {
      return null;
    }
  }
  return clean;
}

export function createRelay({ callTimeoutMs = 30_000, log = () => {} } = {}) {
  /** connectorKey -> { deviceHash, ws, tools, pending: Map, hits: number[] } */
  const devices = new Map();

  const entryFor = (connectorKey) => devices.get(connectorKey);

  function rememberDevice(connectorKey, deviceHash) {
    if (devices.size >= MAX_DEVICES) {
      for (const [key, entry] of devices) {
        if (!entry.ws) {
          devices.delete(key);
          break;
        }
      }
      if (devices.size >= MAX_DEVICES) return null;
    }
    const entry = { deviceHash, ws: null, tools: null, pending: new Map(), hits: [] };
    devices.set(connectorKey, entry);
    return entry;
  }

  function failPending(entry, text) {
    for (const [id, call] of entry.pending) {
      clearTimeout(call.timer);
      call.resolve({ content: [{ type: 'text', text }], isError: true });
      entry.pending.delete(id);
    }
  }

  function callPhone(entry, tool, args) {
    return new Promise((resolve) => {
      const id = crypto.randomUUID();
      const timer = setTimeout(() => {
        entry.pending.delete(id);
        resolve({ content: [{ type: 'text', text: 'Aurora did not answer in time.' }], isError: true });
      }, callTimeoutMs);
      entry.pending.set(id, { resolve, timer });
      try {
        entry.ws.send(JSON.stringify({ type: 'call', id, tool, arguments: args }));
      } catch {
        clearTimeout(timer);
        entry.pending.delete(id);
        resolve({ content: [{ type: 'text', text: NOT_CONNECTED }], isError: true });
      }
    });
  }

  // Unknown connector keys get their own bounded counters, so guessing keys cannot skip the limit.
  const strangerHits = new Map();

  /** Counts `cost` requests against the window and reports whether the limit is exceeded. */
  function rateLimited(connectorKey, cost = 1) {
    const now = Date.now();
    let hits;
    const entry = entryFor(connectorKey);
    if (entry) {
      hits = entry.hits;
    } else {
      if (!strangerHits.has(connectorKey) && strangerHits.size >= MAX_DEVICES) {
        strangerHits.delete(strangerHits.keys().next().value);
      }
      hits = strangerHits.get(connectorKey) ?? [];
      strangerHits.delete(connectorKey);
      strangerHits.set(connectorKey, hits);
    }
    const fresh = hits.filter((t) => now - t < RATE_WINDOW_MS);
    for (let i = 0; i < cost; i += 1) fresh.push(now);
    if (entry) entry.hits = fresh;
    else {
      strangerHits.set(connectorKey, fresh);
    }
    return fresh.length > RATE_LIMIT;
  }

  async function handleRpc(connectorKey, message) {
    const hasId = message && Object.hasOwn(message, 'id');
    // Only the JSON-RPC id types are echoed back; an object or array id is refused, never reflected.
    const safeId = message && (typeof message.id === 'string' || typeof message.id === 'number' || message.id === null)
      ? message.id
      : null;
    const reply = (result) => ({ jsonrpc: '2.0', id: safeId, result });
    const fail = (code, text) => ({ jsonrpc: '2.0', id: safeId, error: { code, message: text } });

    if (!message || typeof message !== 'object' || Array.isArray(message)) {
      return fail(-32600, 'Invalid request');
    }
    if (message.jsonrpc !== '2.0' || typeof message.method !== 'string') {
      return fail(-32600, 'Invalid request');
    }
    if (hasId && safeId === null && message.id !== null) {
      return fail(-32600, 'Invalid request id');
    }
    if (!hasId) return null; // a notification: nothing to answer

    const entry = entryFor(connectorKey);
    switch (message.method) {
      case 'initialize': {
        const asked = message.params?.protocolVersion;
        return reply({
          protocolVersion: PROTOCOL_VERSIONS.includes(asked) ? asked : PROTOCOL_VERSIONS[0],
          capabilities: { tools: { listChanged: false } },
          serverInfo: { name: 'aurora', version: '1' },
        });
      }
      case 'ping':
        return reply({});
      case 'tools/list':
        return reply({ tools: entry?.tools ?? DEFAULT_TOOLS });
      case 'tools/call': {
        const name = message.params?.name;
        const args = message.params?.arguments ?? {};
        if (typeof name !== 'string' || typeof args !== 'object' || Array.isArray(args)) {
          return fail(-32602, 'Invalid params');
        }
        if (!entry?.ws) return reply({ content: [{ type: 'text', text: NOT_CONNECTED }], isError: true });
        return reply(await callPhone(entry, name, args));
      }
      default:
        return fail(-32601, 'Method not found');
    }
  }

  async function readBody(req) {
    const chunks = [];
    let size = 0;
    for await (const chunk of req) {
      size += chunk.length;
      if (size > MAX_BODY_BYTES) throw Object.assign(new Error('too large'), { status: 413 });
      chunks.push(chunk);
    }
    return Buffer.concat(chunks).toString('utf8');
  }

  const send = (res, status, body, headers = {}) => {
    res.writeHead(status, { 'Cache-Control': 'no-store', ...headers });
    res.end(body);
  };

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, 'http://relay');
    if (url.pathname === '/healthz') return send(res, 200, 'ok', { 'Content-Type': 'text/plain' });

    const match = /^\/mcp\/([0-9a-f]{64})$/.exec(url.pathname);
    if (!match) return send(res, 404, 'Not found', { 'Content-Type': 'text/plain' });
    if (req.method !== 'POST') return send(res, 405, 'Method not allowed', { Allow: 'POST' });
    const connectorKey = match[1];

    if (rateLimited(connectorKey)) return send(res, 429, 'Too many requests', { 'Retry-After': '10' });

    try {
      let body;
      try {
        body = await readBody(req);
      } catch (error) {
        return send(res, error.status ?? 400, 'Bad request', { 'Content-Type': 'text/plain' });
      }
      let parsed;
      try {
        parsed = JSON.parse(body);
      } catch {
        return send(
          res,
          400,
          JSON.stringify({ jsonrpc: '2.0', id: null, error: { code: -32700, message: 'Parse error' } }),
          { 'Content-Type': 'application/json' },
        );
      }

      const batch = Array.isArray(parsed);
      const messages = batch ? parsed.slice(0, MAX_BATCH) : [parsed];
      // Every message in a batch counts against the window, not just the HTTP request.
      if (batch && messages.length > 1 && rateLimited(connectorKey, messages.length - 1)) {
        return send(res, 429, 'Too many requests', { 'Retry-After': '10' });
      }
      const answers = [];
      for (const message of messages) {
        const answer = await handleRpc(connectorKey, message);
        if (answer) answers.push(answer);
      }
      if (answers.length === 0) return send(res, 202, '');
      return send(res, 200, JSON.stringify(batch ? answers : answers[0]), { 'Content-Type': 'application/json' });
    } catch (error) {
      log(`request failed ${tag(connectorKey)}: ${error?.name ?? 'error'}`);
      if (!res.headersSent) return send(res, 500, 'Internal error', { 'Content-Type': 'text/plain' });
      res.destroy();
    }
  });
  server.requestTimeout = 15_000;
  server.headersTimeout = 10_000;

  const wss = new WebSocketServer({ noServer: true, maxPayload: MAX_FRAME_BYTES });
  /** remote address -> phone sockets open from it now */
  const socketsByIp = new Map();

  server.on('upgrade', (req, socket, head) => {
    const refuse = (status, text) => {
      socket.write(`HTTP/1.1 ${status} ${text}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n`);
      socket.destroy();
    };
    const match = /^\/device\/([0-9a-f]{64})$/.exec(new URL(req.url, 'http://relay').pathname);
    if (!match) return refuse(404, 'Not Found');
    const bearer = /^Bearer ([0-9a-f]{64})$/.exec(req.headers.authorization ?? '');
    if (!bearer) return refuse(401, 'Unauthorized');

    const connectorKey = match[1];
    const deviceHash = sha256(bearer[1]);
    let entry = entryFor(connectorKey);
    if (entry && !crypto.timingSafeEqual(entry.deviceHash, deviceHash)) return refuse(403, 'Forbidden');
    if (!entry) entry = rememberDevice(connectorKey, deviceHash);
    if (!entry) return refuse(503, 'Service Unavailable');

    const ip = socket.remoteAddress ?? 'unknown';
    if ((socketsByIp.get(ip) ?? 0) >= MAX_SOCKETS_PER_IP) return refuse(429, 'Too Many Requests');

    wss.handleUpgrade(req, socket, head, (ws) => {
      socketsByIp.set(ip, (socketsByIp.get(ip) ?? 0) + 1);
      ws.on('close', () => {
        const left = (socketsByIp.get(ip) ?? 1) - 1;
        if (left > 0) socketsByIp.set(ip, left);
        else socketsByIp.delete(ip);
      });
      if (entry.ws) entry.ws.terminate(); // the same phone reconnecting: the newest connection wins
      entry.ws = ws;
      ws.isAlive = true;
      log(`phone connected ${tag(connectorKey)}`);

      ws.on('pong', () => {
        ws.isAlive = true;
      });
      ws.on('message', (data) => {
        ws.isAlive = true;
        let message;
        try {
          message = JSON.parse(data.toString('utf8'));
        } catch {
          return;
        }
        if (message?.type === 'hello') {
          const tools = sanitizeTools(message.tools);
          if (tools) entry.tools = tools;
        } else if (message?.type === 'result' && typeof message.id === 'string') {
          const call = entry.pending.get(message.id);
          if (!call) return;
          clearTimeout(call.timer);
          entry.pending.delete(message.id);
          const content = sanitizeContent(message.content);
          call.resolve(
            content
              ? { content, isError: message.isError === true }
              : { content: [{ type: 'text', text: 'Aurora sent an answer the relay could not read.' }], isError: true },
          );
        }
        // anything else, including the phone's keep-alive "ping", only counts as traffic
      });
      ws.on('close', () => {
        if (entry.ws === ws) {
          entry.ws = null;
          entry.tools = null; // a phone that is gone should not leave its tool list in memory
          failPending(entry, NOT_CONNECTED);
          log(`phone left ${tag(connectorKey)}`);
        }
      });
      ws.on('error', () => ws.terminate());
    });
  });

  const heartbeat = setInterval(() => {
    for (const entry of devices.values()) {
      const ws = entry.ws;
      if (!ws) continue;
      if (!ws.isAlive) {
        ws.terminate();
        continue;
      }
      ws.isAlive = false;
      ws.ping();
    }
  }, HEARTBEAT_MS);
  heartbeat.unref();

  return {
    server,
    close: () =>
      new Promise((resolve) => {
        clearInterval(heartbeat);
        for (const entry of devices.values()) {
          failPending(entry, NOT_CONNECTED);
          entry.ws?.terminate();
        }
        wss.close();
        server.closeAllConnections?.();
        server.close(() => resolve());
      }),
  };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  const port = Number(process.env.PORT ?? 8080);
  const relay = createRelay({ log: (line) => console.log(line) });
  relay.server.listen(port, '0.0.0.0', () => console.log(`aurora relay listening on ${port}`));
  const stop = () => relay.close().then(() => process.exit(0));
  process.on('SIGTERM', stop);
  process.on('SIGINT', stop);
  // One bad request must never take down the relay for every connected phone.
  process.on('uncaughtException', (error) => console.error('uncaught', error?.name ?? 'error'));
  process.on('unhandledRejection', (error) => console.error('unhandled', error?.name ?? 'error'));
}
