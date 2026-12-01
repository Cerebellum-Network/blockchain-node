// Shared helpers for the smoke tools: local-endpoint guard, argument parsing, timeouts.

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
