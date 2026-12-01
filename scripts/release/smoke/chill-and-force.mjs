// Forces a validator-set change on a LOCAL smoke chain: sudo(sudo_as(<stash>, staking.chill())), then
// sudo(staking.force_new_era()), both as //Alice, with read-back.
// Usage: node chill-and-force.mjs --rpc ws://127.0.0.1:9944 --stash <dev URI or SS58 address> [--timeout <seconds>]
// Prints one JSON summary line; exit code 0 only if the stash is no longer a validator candidate and ForceEra is
// ForceNew.
import { ApiPromise, WsProvider } from '@polkadot/api';
import { Keyring } from '@polkadot/keyring';
import { cryptoWaitReady } from '@polkadot/util-crypto';

import { assertLocal, parseArgs, waitFor } from './local.mjs';

const DEFAULT_TIMEOUT_SECS = 300;

const summary = { ok: false };
const finish = (code) => {
  console.log(JSON.stringify(summary));
  process.exit(code);
};

function sudoOutcome(api, events) {
  const sudid = events.find(({ event }) => api.events.sudo.Sudid.is(event));
  if (!sudid) return 'no sudo.Sudid event';
  const outer = sudid.event.data[0];
  if (outer.isErr) return `Sudid Err: ${outer.asErr.toString()}`;
  const as = events.find(({ event }) => api.events.sudo.SudoAsDone.is(event));
  if (as && as.event.data[0].isErr) return `SudoAsDone Err: ${as.event.data[0].asErr.toString()}`;
  return null;
}

async function submit(api, signer, call, timeoutMs, what) {
  return waitFor(timeoutMs, what, (resolve, reject) => {
    call
      .signAndSend(signer, ({ status, events, dispatchError }) => {
        if (dispatchError) reject(new Error(`${what}: ${dispatchError.toString()}`));
        if (status.isFinalized) {
          const failure = sudoOutcome(api, events);
          if (failure) reject(new Error(`${what}: ${failure}`));
          else resolve(status.asFinalized.toHex());
        }
      })
      .catch(reject);
  });
}

try {
  const args = parseArgs(process.argv.slice(2), {
    rpc: 'ws://127.0.0.1:9944',
    stash: null,
    timeout: String(DEFAULT_TIMEOUT_SECS),
  });
  summary.rpc = args.rpc;
  assertLocal(args.rpc);
  if (args.stash === null) throw new Error('--stash is required');

  await cryptoWaitReady();
  const keyring = new Keyring({ type: 'sr25519' });
  const stash = args.stash.startsWith('//') ? keyring.addFromUri(args.stash).address : args.stash;
  summary.stash = stash;
  const alice = keyring.addFromUri('//Alice');
  const timeoutMs = Number(args.timeout) * 1000;
  const api = await waitFor(timeoutMs, `a connection to ${args.rpc}`, (resolve, reject) => {
    ApiPromise.create({ provider: new WsProvider(args.rpc), noInitWarn: true }).then(resolve, reject);
  });

  const isCandidate = async () => (await api.query.staking.validators.keys()).some((k) => k.args[0].toString() === stash);
  summary.candidateBefore = await isCandidate();

  summary.chillBlock = await submit(
    api, alice, api.tx.sudo.sudo(api.tx.sudo.sudoAs(stash, api.tx.staking.chill())), timeoutMs, 'chill');
  summary.forceBlock = await submit(
    api, alice, api.tx.sudo.sudo(api.tx.staking.forceNewEra()), timeoutMs, 'force_new_era');

  summary.candidateAfter = await isCandidate();
  summary.forceEra = (await api.query.staking.forceEra()).toString();
  if (summary.candidateAfter) throw new Error(`${stash} is still a validator candidate after chill`);
  if (summary.forceEra !== 'ForceNew') throw new Error(`ForceEra is ${summary.forceEra}, expected ForceNew`);

  summary.ok = true;
  await api.disconnect();
  finish(0);
} catch (e) {
  summary.error = e.message;
  finish(1);
}
