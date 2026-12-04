// Shared helpers for the smoke tools: local-endpoint guard, argument parsing, timeouts.
import { ApiPromise, WsProvider } from '@polkadot/api';
import { u8aEq } from '@polkadot/util';
import { decodeAddress } from '@polkadot/util-crypto';

const RETRY_DELAY_MS = 2500;
// The outer wait outlasts the provider's own request timeout, so a slow request reports itself.
const CONNECT_GRACE_MS = 5000;

const LOCAL_HOSTS = new Set(['127.0.0.1', 'localhost', '[::1]', '::1']);

/** Throws unless `url` is a ws(s)/http(s) URL on this machine. */
export function assertLocal(url) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error(`refusing: ${url} is not a URL`);
  }
  if (!['ws:', 'wss:', 'http:', 'https:'].includes(parsed.protocol) || !LOCAL_HOSTS.has(parsed.hostname)) {
    throw new Error(`refusing: ${url} is not a local endpoint (127.0.0.1 or localhost only)`);
  }
}

/** `--name value` pairs into an object; unknown names are an error. */
export function parseArgs(argv, defaults) {
  const out = { ...defaults };
  for (let i = 0; i < argv.length; i += 2) {
    const name = argv[i]?.replace(/^--/, '');
    if (!argv[i]?.startsWith('--') || !(name in defaults) || argv[i + 1] === undefined) {
      throw new Error(`bad argument: ${argv[i]}; known: ${Object.keys(defaults).map((k) => `--${k}`).join(' ')}`);
    }
    out[name] = argv[i + 1];
  }
  return out;
}

/** A promise from `executor` that rejects with a named timeout after `ms`. */
export function waitFor(ms, what, executor) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error(`timed out waiting for ${what}`)), ms);
    executor(
      (v) => {
        clearTimeout(timer);
        resolve(v);
      },
      (e) => {
        clearTimeout(timer);
        reject(e);
      },
    );
  });
}

/**
 * True if two addresses (any SS58 prefix, or hex) are the same account. Comparing address strings is wrong:
 * the API formats addresses with the chain's SS58 prefix, a dev keyring with prefix 42.
 */
export function isSameAccount(a, b) {
  return u8aEq(decodeAddress(a.toString()), decodeAddress(b.toString()));
}

/**
 * Connects with `timeoutMs` as the provider's per-request timeout. The default (60 s) is shorter than the
 * metadata fetch the API makes after a runtime upgrade.
 */
export function makeProvider(url, timeoutMs) {
  return new WsProvider(url, RETRY_DELAY_MS, {}, timeoutMs);
}

export function connect(url, timeoutMs) {
  return waitFor(timeoutMs + CONNECT_GRACE_MS, `a connection to ${url}`, (resolve, reject) => {
    ApiPromise.create({ provider: makeProvider(url, timeoutMs), noInitWarn: true }).then(resolve, reject);
  });
}

/** Turns a rejection or exception nobody awaited (e.g. inside the API) into the JSON summary and exit 1. */
export function guardUnhandled(summary, finish) {
  const fail = (e) => {
    summary.error = `unhandled: ${e?.message ?? String(e)}`;
    finish(1);
  };
  process.on('unhandledRejection', fail);
  process.on('uncaughtException', fail);
}
