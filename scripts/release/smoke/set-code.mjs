// Upgrades the runtime of a LOCAL smoke chain: sudo.sudoUncheckedWeight(system.setCode(wasm)) as //Alice.
// Usage: node set-code.mjs --rpc ws://127.0.0.1:9944 --wasm <file> --expect-current <spec> --expect-new <spec>
//                          [--blake2 <0x…>] [--watch <blocks>] [--timeout <seconds>]
// Prints one JSON summary line; exit code 0 only if the upgrade was enacted and finality continued.
import { readFileSync } from 'node:fs';

import { ApiPromise, WsProvider } from '@polkadot/api';
import { Keyring } from '@polkadot/keyring';
import { u8aToHex } from '@polkadot/util';
import { blake2AsHex, cryptoWaitReady } from '@polkadot/util-crypto';

import { assertLocal, parseArgs, waitFor } from './local.mjs';

const DEFAULT_WATCH_BLOCKS = 20;
const DEFAULT_TIMEOUT_SECS = 600;

const summary = { ok: false };
const finish = (code) => {
  console.log(JSON.stringify(summary));
  process.exit(code);
};

try {
  const args = parseArgs(process.argv.slice(2), {
    rpc: 'ws://127.0.0.1:9944',
    wasm: null,
    'expect-current': null,
    'expect-new': null,
    blake2: null,
    watch: String(DEFAULT_WATCH_BLOCKS),
    timeout: String(DEFAULT_TIMEOUT_SECS),
  });
  summary.rpc = args.rpc;
  assertLocal(args.rpc);
  for (const k of ['wasm', 'expect-current', 'expect-new']) {
    if (args[k] === null) throw new Error(`--${k} is required`);
  }
  const wasm = readFileSync(args.wasm);
  summary.wasm = { path: args.wasm, bytes: wasm.length, blake2: blake2AsHex(wasm) };
  if (args.blake2 !== null && summary.wasm.blake2 !== args.blake2.toLowerCase()) {
    throw new Error(`wasm blake2 ${summary.wasm.blake2} is not the expected ${args.blake2}`);
  }

  await cryptoWaitReady();
  const timeoutMs = Number(args.timeout) * 1000;
  const api = await waitFor(timeoutMs, `a connection to ${args.rpc}`, (resolve, reject) => {
    ApiPromise.create({ provider: new WsProvider(args.rpc), noInitWarn: true }).then(resolve, reject);
  });

  summary.specBefore = api.runtimeVersion.specVersion.toNumber();
  if (summary.specBefore !== Number(args['expect-current'])) {
    throw new Error(`current specVersion ${summary.specBefore}, expected ${args['expect-current']}`);
  }

  const alice = new Keyring({ type: 'sr25519' }).addFromUri('//Alice');
  const call = api.tx.sudo.sudoUncheckedWeight(api.tx.system.setCode(u8aToHex(wasm)), {
    refTime: 0,
    proofSize: 0,
  });

  const result = await waitFor(timeoutMs, 'set_code inclusion and finalisation', (resolve, reject) => {
    call
      .signAndSend(alice, ({ status, events, dispatchError }) => {
        if (dispatchError) reject(new Error(`set_code dispatch error: ${dispatchError.toString()}`));
        if (status.isFinalized) resolve({ block: status.asFinalized.toHex(), events });
      })
      .catch(reject);
  });
  summary.finalizedIn = result.block;

  const sudid = result.events.find(({ event }) => api.events.sudo.Sudid.is(event));
  if (!sudid) throw new Error('no sudo.Sudid event');
  const sudoResult = sudid.event.data[0];
  if (sudoResult.isErr) {
    const err = sudoResult.asErr;
    const detail = err.isModule ? api.registry.findMetaError(err.asModule) : null;
    throw new Error(`Sudid Err: ${detail ? `${detail.section}.${detail.name}` : err.toString()}`);
  }
  summary.codeUpdated = result.events.some(({ event }) => api.events.system.CodeUpdated.is(event));

  summary.specAfter = await waitFor(timeoutMs, 'the new runtime version', (resolve) => {
    api.rpc.state.subscribeRuntimeVersion((v) => {
      if (v.specVersion.toNumber() !== summary.specBefore) resolve(v.specVersion.toNumber());
    });
  });
  if (summary.specAfter !== Number(args['expect-new'])) {
    throw new Error(`new specVersion ${summary.specAfter}, expected ${args['expect-new']}`);
  }

  const start = (await api.rpc.chain.getHeader(await api.rpc.chain.getFinalizedHead())).number.toNumber();
  const target = start + Number(args.watch);
  summary.finalizedFrom = start;
  summary.finalizedTo = await waitFor(timeoutMs, `${args.watch} more finalised blocks`, (resolve) => {
    api.rpc.chain.subscribeFinalizedHeads((h) => {
      if (h.number.toNumber() >= target) resolve(h.number.toNumber());
    });
  });

  summary.ok = true;
  await api.disconnect();
  finish(0);
} catch (e) {
  summary.error = e.message;
  finish(1);
}
