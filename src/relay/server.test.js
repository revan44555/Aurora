import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import { after, before, describe, test } from 'node:test';
import WebSocket from 'ws';
import { createRelay } from './server.js';

const key = () => crypto.randomBytes(32).toString('hex');

let relay;
let base;
let wsBase;

before(async () => {
  relay = createRelay({ callTimeoutMs: 400 });
  await new Promise((resolve) => relay.server.listen(0, '127.0.0.1', resolve));
  const { port } = relay.server.address();
  base = `http://127.0.0.1:${port}`;
  wsBase = `ws://127.0.0.1:${port}`;
});

after(() => relay.close());

const rpc = async (connectorKey, method, params, id = 1) => {
  const res = await fetch(`${base}/mcp/${connectorKey}`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' },
    body: JSON.stringify({ jsonrpc: '2.0', id, method, params }),
  });
  return { status: res.status, body: res.status === 200 ? await res.json() : await res.text() };
};

/** A fake phone: connects, says hello, and answers calls through `onCall`. */
const phone = (connectorKey, deviceKey, { tools, onCall } = {}) =>
  new Promise((resolve, reject) => {
    const ws = new WebSocket(`${wsBase}/device/${connectorKey}`, { headers: { Authorization: `Bearer ${deviceKey}` } });
    ws.on('open', () => {
      if (tools) ws.send(JSON.stringify({ type: 'hello', version: 1, tools }));
      // the relay handles the hello before any call, so a short pause keeps the test honest
      setTimeout(() => resolve(ws), 50);
    });
    ws.on('message', (data) => {
      const message = JSON.parse(data.toString());
      if (message.type === 'call' && onCall) onCall(ws, message);
    });
    ws.on('unexpected-response', (_req, res) => reject(Object.assign(new Error('refused'), { status: res.statusCode })));
    ws.on('error', reject);
  });

const answer = (ws, id, text, isError = false) =>
  ws.send(JSON.stringify({ type: 'result', id, isError, content: [{ type: 'text', text }] }));

describe('HTTP side', () => {
  test('health check answers', async () => {
    const res = await fetch(`${base}/healthz`);
    assert.equal(res.status, 200);
  });

  test('anything but /mcp/<64 hex> is not found, and GET is refused', async () => {
    assert.equal((await fetch(`${base}/mcp/short`, { method: 'POST' })).status, 404);
    assert.equal((await fetch(`${base}/`)).status, 404);
    assert.equal((await fetch(`${base}/mcp/${key()}`)).status, 405);
  });

  test('initialize succeeds with the phone off and echoes a known protocol version', async () => {
    const { body } = await rpc(key(), 'initialize', { protocolVersion: '2025-03-26' });
    assert.equal(body.result.protocolVersion, '2025-03-26');
    assert.deepEqual(body.result.capabilities, { tools: { listChanged: false } });
  });

  test('an unknown protocol version gets the newest one the relay speaks', async () => {
    const { body } = await rpc(key(), 'initialize', { protocolVersion: '1999-01-01' });
    assert.equal(body.result.protocolVersion, '2025-06-18');
  });

  test('tools/list falls back to list_projects while no phone has connected', async () => {
    const { body } = await rpc(key(), 'tools/list');
    assert.deepEqual(body.result.tools.map((t) => t.name), ['list_projects']);
  });

  test('tools/call with the phone off is a tool error, not a protocol error', async () => {
    const { body } = await rpc(key(), 'tools/call', { name: 'list_projects', arguments: {} });
    assert.equal(body.result.isError, true);
    assert.match(body.result.content[0].text, /not connected/);
  });

  test('a notification gets 202 and no body', async () => {
    const res = await fetch(`${base}/mcp/${key()}`, {
      method: 'POST',
      body: JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }),
    });
    assert.equal(res.status, 202);
  });

  test('bad JSON, bad requests and unknown methods get JSON-RPC errors', async () => {
    const k = key();
    const bad = await fetch(`${base}/mcp/${k}`, { method: 'POST', body: '{nope' });
    assert.equal(bad.status, 400);
    assert.equal((await bad.json()).error.code, -32700);
    assert.equal((await rpc(k, 'no/such')).body.error.code, -32601);
    assert.equal((await rpc(k, 'tools/call', { arguments: {} })).body.error.code, -32602);
  });

  test('a body over the limit is refused', async () => {
    const res = await fetch(`${base}/mcp/${key()}`, { method: 'POST', body: 'x'.repeat(70 * 1024) });
    assert.equal(res.status, 413);
  });

  test('a flood on one connector key is slowed down', async () => {
    const k = key();
    const device = key();
    const ws = await phone(k, device); // rate limiting needs a known connector
    const statuses = [];
    for (let i = 0; i < 70; i += 1) statuses.push((await rpc(k, 'ping', undefined, i)).status);
    ws.close();
    assert.ok(statuses.includes(429));
    assert.equal(statuses[0], 200);
  });

  test('an object or array id is refused and never echoed back', async () => {
    const res = await fetch(`${base}/mcp/${key()}`, {
      method: 'POST',
      body: JSON.stringify({ jsonrpc: '2.0', id: { evil: [1, 2] }, method: 'ping' }),
    });
    const body = await res.json();
    assert.equal(body.error.code, -32600);
    assert.equal(body.id, null);
  });

  test('a deeply nested id cannot crash the relay, and the relay keeps answering', async () => {
    const deep = '['.repeat(20_000) + ']'.repeat(20_000);
    const k = key();
    const bad = await fetch(`${base}/mcp/${k}`, {
      method: 'POST',
      body: `{"jsonrpc":"2.0","id":${deep},"method":"ping"}`,
    });
    assert.ok(bad.status === 200 || bad.status === 400 || bad.status === 500);
    const after = await rpc(k, 'ping', undefined, 7);
    assert.equal(after.status, 200);
    assert.equal(after.body.id, 7);
  });

  test('every message in a batch counts against the rate limit', async () => {
    const k = key();
    const device = key();
    const ws = await phone(k, device);
    const batch = Array.from({ length: 20 }, (_, i) => ({ jsonrpc: '2.0', id: i, method: 'ping' }));
    const statuses = [];
    for (let i = 0; i < 4; i += 1) {
      const res = await fetch(`${base}/mcp/${k}`, { method: 'POST', body: JSON.stringify(batch) });
      statuses.push(res.status);
    }
    ws.close();
    assert.equal(statuses[0], 200);
    assert.ok(statuses.includes(429), `expected a 429 among ${statuses}`);
  });

  test('unknown connector keys are rate limited too', async () => {
    const k = key();
    const statuses = [];
    for (let i = 0; i < 70; i += 1) statuses.push((await rpc(k, 'ping', undefined, i)).status);
    assert.ok(statuses.includes(429));
  });

  test('one address cannot open an unbounded number of phone sockets', async () => {
    const sockets = [];
    let refused = null;
    for (let i = 0; i < 25 && !refused; i += 1) {
      try {
        sockets.push(await phone(key(), key()));
      } catch (error) {
        refused = error.status;
      }
    }
    sockets.forEach((ws) => ws.close());
    // the relay counts a socket out only when the server sees it close
    await new Promise((resolve) => setTimeout(resolve, 200));
    assert.equal(refused, 429);
  });

  test('a tool list whose schemas add up to too much is refused as a whole', async () => {
    const k = key();
    const device = key();
    const bulky = Array.from({ length: 20 }, (_, i) => ({
      name: `tool_${i}`,
      description: 'x',
      inputSchema: { type: 'object', description: 'y'.repeat(7_000) },
    }));
    const ws = await phone(k, device, { tools: bulky });
    const { result } = (await rpc(k, 'tools/list')).body;
    ws.close();
    assert.equal(result.tools[0].name, 'list_projects');
  });

  test('a phone that leaves takes its tool list with it', async () => {
    const k = key();
    const device = key();
    const ws = await phone(k, device, {
      tools: [{ name: 'custom_tool', description: 'x', inputSchema: { type: 'object' } }],
    });
    assert.equal((await rpc(k, 'tools/list')).body.result.tools[0].name, 'custom_tool');
    ws.close();
    await new Promise((resolve) => setTimeout(resolve, 100));
    assert.equal((await rpc(k, 'tools/list')).body.result.tools[0].name, 'list_projects');
  });
});

describe('phone side', () => {
  test('a call is forwarded to the phone and its answer comes back', async () => {
    const k = key();
    const ws = await phone(k, key(), {
      tools: [{ name: 'list_projects', description: 'x', inputSchema: { type: 'object' } }],
      onCall: (socket, message) => {
        assert.equal(message.tool, 'list_projects');
        assert.deepEqual(message.arguments, { limit: 3 });
        answer(socket, message.id, '[{"name":"Holiday"}]');
      },
    });
    const { body } = await rpc(k, 'tools/call', { name: 'list_projects', arguments: { limit: 3 } });
    assert.equal(body.result.isError, false);
    assert.equal(body.result.content[0].text, '[{"name":"Holiday"}]');
    ws.close();
  });

  test('the phone\'s own tool list replaces the default one', async () => {
    const k = key();
    const ws = await phone(k, key(), { tools: [{ name: 'only_this', description: 'd', inputSchema: { type: 'object' } }] });
    const { body } = await rpc(k, 'tools/list');
    assert.deepEqual(body.result.tools.map((t) => t.name), ['only_this']);
    ws.close();
  });

  test('a phone that never answers gets a timeout tool error', async () => {
    const k = key();
    const ws = await phone(k, key(), { onCall: () => {} });
    const { body } = await rpc(k, 'tools/call', { name: 'list_projects', arguments: {} });
    assert.equal(body.result.isError, true);
    assert.match(body.result.content[0].text, /did not answer/);
    ws.close();
  });

  test('an unreadable answer from the phone becomes a tool error', async () => {
    const k = key();
    const ws = await phone(k, key(), {
      onCall: (socket, message) => socket.send(JSON.stringify({ type: 'result', id: message.id, content: 'nope' })),
    });
    const { body } = await rpc(k, 'tools/call', { name: 'list_projects', arguments: {} });
    assert.equal(body.result.isError, true);
    ws.close();
  });

  test('a picture from the phone is passed on, and a bad one is not', async () => {
    const k = key();
    const jpeg = Buffer.from('not really a jpeg, but valid base64').toString('base64');
    const replies = [
      [{ type: 'image', data: jpeg, mimeType: 'image/jpeg' }, { type: 'text', text: 'frame' }],
      [{ type: 'image', data: jpeg, mimeType: 'image/svg+xml' }],
      [{ type: 'image', data: 'not base64 !!', mimeType: 'image/png' }],
      [{ type: 'image', data: 'A'.repeat(200_001), mimeType: 'image/png' }],
    ];
    let next = 0;
    const ws = await phone(k, key(), {
      onCall: (socket, message) =>
        socket.send(JSON.stringify({ type: 'result', id: message.id, content: replies[next++] })),
    });
    const good = (await rpc(k, 'tools/call', { name: 'get_frame', arguments: {} })).body.result;
    assert.equal(good.isError, false);
    assert.deepEqual(good.content[0], { type: 'image', data: jpeg, mimeType: 'image/jpeg' });
    assert.equal(good.content[1].text, 'frame');
    for (let i = 0; i < 3; i += 1) {
      const bad = (await rpc(k, 'tools/call', { name: 'get_frame', arguments: {} }, 10 + i)).body.result;
      assert.equal(bad.isError, true, `reply ${i + 1} is refused`);
      assert.match(bad.content[0].text, /could not read/);
    }
    ws.close();
  });

  test('a tool whose schema is too large is refused and the old list stays', async () => {
    const k = key();
    const huge = { type: 'object', properties: { x: { type: 'string', description: 'y'.repeat(9_000) } } };
    const ws = await phone(k, key(), { tools: [{ name: 'big', description: 'd', inputSchema: huge }] });
    const { body } = await rpc(k, 'tools/list');
    assert.deepEqual(body.result.tools.map((t) => t.name), ['list_projects']);
    ws.close();
  });

  test('when the phone drops mid-call the call fails at once', async () => {
    const k = key();
    const ws = await phone(k, key(), { onCall: (socket) => socket.close() });
    const started = Date.now();
    const { body } = await rpc(k, 'tools/call', { name: 'list_projects', arguments: {} });
    assert.equal(body.result.isError, true);
    assert.ok(Date.now() - started < 380, 'answered before the 400 ms timeout');
    ws.close();
  });

  test('a phone without the bearer header, or with a malformed one, is refused', async () => {
    const k = key();
    await assert.rejects(
      new Promise((resolve, reject) => {
        const ws = new WebSocket(`${wsBase}/device/${k}`);
        ws.on('open', resolve);
        ws.on('unexpected-response', (_r, res) => reject(Object.assign(new Error('refused'), { status: res.statusCode })));
        ws.on('error', reject);
      }),
      (error) => error.status === 401,
    );
    await assert.rejects(phone(k, 'short'), (error) => error.status === 401);
  });

  test('another device key cannot take over a claimed connector key', async () => {
    const k = key();
    const owner = key();
    const ws = await phone(k, owner);
    await assert.rejects(phone(k, key()), (error) => error.status === 403);
    ws.close();
    // the real phone can come back, and the claim survives its disconnect
    await new Promise((r) => setTimeout(r, 50));
    const again = await phone(k, owner);
    again.close();
    await assert.rejects(phone(k, key()), (error) => error.status === 403);
  });

  test('a reconnecting phone replaces its old connection', async () => {
    const k = key();
    const device = key();
    const first = await phone(k, device);
    const closed = new Promise((resolve) => first.on('close', resolve));
    const second = await phone(k, device, {
      onCall: (socket, message) => answer(socket, message.id, 'from the new one'),
    });
    await closed;
    const { body } = await rpc(k, 'tools/call', { name: 'list_projects', arguments: {} });
    assert.equal(body.result.content[0].text, 'from the new one');
    second.close();
  });
});
