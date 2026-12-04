// Prints the genesis patch for an N-validator smoke chain on the Cere Mainnet runtime (spec 73158).
// Every key is derived here from the well-known `//<Name>` dev seeds; nothing else is a key.
// Usage: node gen-patch.mjs <N>   (N = 2 or 4)
import { Keyring } from '@polkadot/keyring';
import { cryptoWaitReady } from '@polkadot/util-crypto';

const NAMES = ['Alice', 'Bob', 'Charlie', 'Dave'];
const UNIT = 10n ** 10n; // CERE has 10 decimals
const ENDOWMENT = 1_000_000n * UNIT;
const BOND = 100_000n * UNIT;
const SS58_GENERIC = 42;

const n = Number(process.argv[2]);
if (!Number.isInteger(n) || n < 1 || n > NAMES.length) {
  console.error(`usage: node gen-patch.mjs <N>, 1 <= N <= ${NAMES.length}`);
  process.exit(2);
}

await cryptoWaitReady();
const sr = new Keyring({ type: 'sr25519', ss58Format: SS58_GENERIC });
const ed = new Keyring({ type: 'ed25519', ss58Format: SS58_GENERIC });

const account = (uri) => sr.addFromUri(uri).address;
const validators = NAMES.slice(0, n).map((name) => ({
  stash: account(`//${name}//stash`),
  keys: {
    grandpa: ed.addFromUri(`//${name}`).address,
    babe: account(`//${name}`),
    im_online: account(`//${name}`),
    authority_discovery: account(`//${name}`),
  },
}));

// JSON numbers for balances: BigInt is written without quotes and stays exact.
const balance = (v) => ({ toJSON: () => v });
const endowed = [...NAMES.map((name) => account(`//${name}`)), ...validators.map((v) => v.stash)];

const patch = {
  balances: { balances: endowed.map((a) => [a, balance(ENDOWMENT)]) },
  sudo: { key: account('//Alice') },
  session: { keys: validators.map((v) => [v.stash, v.stash, v.keys]) },
  staking: {
    validatorCount: n,
    minimumValidatorCount: 1,
    invulnerables: validators.map((v) => v.stash),
    stakers: validators.map((v) => [v.stash, v.stash, balance(BOND), 'Validator']),
  },
  babe: { epochConfig: { c: [1, 4], allowed_slots: 'PrimaryAndSecondaryPlainSlots' } },
};

const text = JSON.stringify(patch, (_, v) => (typeof v === 'bigint' ? `__BIG__${v}__` : v), 2)
  .replace(/"__BIG__(\d+)__"/g, '$1');
process.stdout.write(`${text}\n`);
