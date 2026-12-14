import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

import { Keyring } from '@polkadot/keyring';
import { u8aToHex } from '@polkadot/util';
import { cryptoWaitReady, decodeAddress } from '@polkadot/util-crypto';
import { WebSocketServer } from 'ws';

import { isSameAccount, makeProvider } from './local.mjs';

const MAINNET_SS58 = 54;
const GENERIC_SS58 = 42;
const SHORT_TIMEOUT_MS = 2000;

test('the same account matches across SS58 prefixes and as hex', async () => {
  await cryptoWaitReady();
  const dave42 = new Keyring({ type: 'sr25519', ss58Format: GENERIC_SS58 }).addFromUri('//Dave//stash').address;
  const dave54 = new Keyring({ type: 'sr25519', ss58Format: MAINNET_SS58 }).addFromUri('//Dave//stash').address;
  const bob42 = new Keyring({ type: 'sr25519', ss58Format: GENERIC_SS58 }).addFromUri('//Bob//stash').address;

  assert.notEqual(dave42, dave54);
  assert.equal(isSameAccount(dave54, dave42), true);
  assert.equal(isSameAccount(u8aToHex(decodeAddress(dave42)), dave54), true);
  assert.equal(isSameAccount(bob42, dave42), false);
});

test('an unawaited rejection still prints the JSON summary and exits 1', () => {
  const local = fileURLToPath(new URL('./local.mjs', import.meta.url));
  const script = `
    import { guardUnhandled } from ${JSON.stringify(local)};
    const summary = { ok: false };
    const finish = (code) => { console.log(JSON.stringify(summary)); process.exit(code); };
    guardUnhandled(summary, finish);
    Promise.reject(new Error('No response received from RPC endpoint in 60s'));
    setTimeout(() => {}, 1000);
  `;
  const run = spawnSync(process.execPath, ['--input-type=module', '-e', script], { encoding: 'utf8' });
  assert.equal(run.status, 1);
  const summary = JSON.parse(run.stdout.trim());
  assert.equal(summary.ok, false);
  assert.match(summary.error, /unhandled: No response received/);
});

test('a request slower than --timeout is rejected by the provider after --timeout', async () => {
  const server = new WebSocketServer({ host: '127.0.0.1', port: 0 });
  await new Promise((resolve) => server.on('listening', resolve));
  const provider = makeProvider(`ws://127.0.0.1:${server.address().port}`, SHORT_TIMEOUT_MS);
  try {
    await provider.isReady;
    const started = Date.now();
    await assert.rejects(provider.send('state_getMetadata', []), /No response received/);
    assert.ok(Date.now() - started < SHORT_TIMEOUT_MS * 3, 'the request was not cut off near --timeout');
  } finally {
    await provider.disconnect();
    for (const client of server.clients) client.terminate();
    server.close();
  }
});
