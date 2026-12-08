import assert from 'node:assert/strict';
import { afterEach, describe, it } from 'node:test';

import {
  makeLocalApiRequest,
  openLocalApiWebSocket,
} from './localApiTransport.ts';

const RELOAD_KEY = 'vk-api-token-reload-at';

type Storage = {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
};

let reloads = 0;
let now = 1_000_000;

const originalFetch = globalThis.fetch;
const originalWindow = globalThis.window;
const originalSession = globalThis.sessionStorage;
const originalWebSocket = globalThis.WebSocket;
const originalNow = Date.now;

function installPage(href: string): void {
  const url = new URL(href);
  globalThis.window = {
    location: {
      protocol: url.protocol,
      host: url.host,
      href: url.href,
      origin: url.origin,
      reload() {
        reloads += 1;
      },
    },
  } as Window & typeof globalThis;
}

function installStorage(options?: {
  throwOn?: 'get' | 'set';
}): Map<string, string> {
  const data = new Map<string, string>();
  const storage: Storage = {
    getItem(key) {
      if (options?.throwOn === 'get') throw new Error('denied');
      return data.has(key) ? data.get(key)! : null;
    },
    setItem(key, value) {
      if (options?.throwOn === 'set') throw new Error('denied');
      data.set(key, value);
    },
  };
  globalThis.sessionStorage = storage as Storage;
  return data;
}

function installFetch(status: number): void {
  globalThis.fetch = (async () =>
    new Response('body', { status })) as typeof fetch;
}

afterEach(() => {
  globalThis.fetch = originalFetch;
  globalThis.window = originalWindow;
  globalThis.sessionStorage = originalSession;
  globalThis.WebSocket = originalWebSocket;
  Date.now = originalNow;
  reloads = 0;
  now = 1_000_000;
});

describe('makeLocalApiRequest token recovery', { concurrency: false }, () => {
  it('reloads once on a same-origin 401 and keeps the response', async () => {
    installPage('http://localhost:3000/');
    const stored = installStorage();
    installFetch(401);
    Date.now = () => now;

    const response = await makeLocalApiRequest('/api/info?code=one-time');

    assert.equal(response.status, 401);
    assert.equal(await response.text(), 'body');
    assert.equal(reloads, 1);
    assert.equal(stored.get(RELOAD_KEY), String(now));
  });

  it('does not reload again until the cooldown has elapsed', async () => {
    installPage('http://localhost:3000/app');
    installStorage();
    installFetch(401);
    Date.now = () => now;

    await makeLocalApiRequest('/api/info');
    now += 29_999;
    await makeLocalApiRequest('/api/info');
    assert.equal(reloads, 1);

    now += 1;
    await makeLocalApiRequest('/api/info');
    assert.equal(reloads, 2);
  });

  it('does not reload for other statuses or another origin', async () => {
    installPage('http://localhost:3000/');
    const stored = installStorage();
    Date.now = () => now;

    const cases = [
      ['http://localhost:3000/api/info', 200],
      ['http://localhost:3000/api/info', 403],
      ['http://127.0.0.1:3000/api/info', 401],
      ['http://localhost:3001/api/info', 401],
      ['http://localhost:3000.evil.example/api/info', 401],
      ['//evil.example/api/info', 401],
      ['http://[', 401],
    ] as const;

    for (const [url, status] of cases) {
      installFetch(status);
      const response = await makeLocalApiRequest(url);
      assert.equal(response.status, status, url);
    }

    assert.equal(reloads, 0);
    assert.equal(stored.size, 0);
  });

  it('does not reload when sessionStorage cannot be used', async () => {
    installPage('http://localhost:3000/');
    installFetch(401);
    Date.now = () => now;

    installStorage({ throwOn: 'get' });
    const blocked = await makeLocalApiRequest('/api/info');
    assert.equal(blocked.status, 401);
    assert.equal(reloads, 0);

    installStorage({ throwOn: 'set' });
    const unstored = await makeLocalApiRequest('/api/info');
    assert.equal(unstored.status, 401);
    assert.equal(reloads, 0);
  });

  it('propagates a fetch failure without reloading', async () => {
    installPage('http://localhost:3000/');
    installStorage();
    globalThis.fetch = (async () => {
      throw new Error('network');
    }) as typeof fetch;

    await assert.rejects(makeLocalApiRequest('/api/info'), /network/);
    assert.equal(reloads, 0);
  });
});

describe('openLocalApiWebSocket', { concurrency: false }, () => {
  it('builds an absolute websocket url from the page', async () => {
    class FakeWebSocket {
      url: string;
      constructor(url: string) {
        this.url = url;
      }
    }
    globalThis.WebSocket = FakeWebSocket as unknown as typeof WebSocket;

    installPage('http://localhost:3000/');
    const relative = await openLocalApiWebSocket('/api/terminal/ws');
    assert.equal(
      (relative as unknown as FakeWebSocket).url,
      'ws://localhost:3000/api/terminal/ws'
    );

    const bare = await openLocalApiWebSocket('api/terminal/ws');
    assert.equal(
      (bare as unknown as FakeWebSocket).url,
      'ws://localhost:3000/api/terminal/ws'
    );

    installPage('https://localhost:3000/');
    const secure = await openLocalApiWebSocket('/api/terminal/ws');
    assert.equal(
      (secure as unknown as FakeWebSocket).url,
      'wss://localhost:3000/api/terminal/ws'
    );

    const absolute = await openLocalApiWebSocket(
      'https://localhost:3000/api/terminal/ws'
    );
    assert.equal(
      (absolute as unknown as FakeWebSocket).url,
      'wss://localhost:3000/api/terminal/ws'
    );

    const already = await openLocalApiWebSocket('wss://example.test/socket');
    assert.equal(
      (already as unknown as FakeWebSocket).url,
      'wss://example.test/socket'
    );
  });
});
