# Smoke chains on the Mainnet runtime

Local chains for testing a client or a runtime upgrade against the runtime Mainnet runs today (spec 73158),
with dev keys only.

| File | What it is |
|------|------------|
| `build-smoke-spec.sh` | Writes `smoke-2.raw.json` and `smoke-4.raw.json` (+ `SHA256SUMS`) from the pinned v7.3.16 runtime |
| `smoke-patch-2.json`, `smoke-patch-4.json` | The genesis patches; regenerate with `node gen-patch.mjs <N>` |
| `gen-patch.mjs` | Derives every key from the `//Alice` … `//Dave` dev seeds |
| `set-code.mjs` | `sudo.sudoUncheckedWeight(system.setCode(wasm))` as `//Alice` on a local node, then checks the new spec and continued finality |
| `chill-and-force.mjs` | `sudo(sudo_as(stash, staking.chill))` + `sudo(staking.forceNewEra)` on a local node, with read-back |

```sh
npm ci                                   # @polkadot/* pinned by package-lock.json
./build-smoke-spec.sh --out out          # needs curl, jq, and chain-spec-builder 16.0.0 (installed if absent)
cere --chain out/smoke-2.raw.json --alice --validator --tmp ...
node set-code.mjs --rpc ws://127.0.0.1:9944 --wasm <runtime.wasm> --expect-current 73158 --expect-new <spec>
```

The chain id is `cere_smoke`. The node runs any chain whose id does not start with `cere_dev` on the cere
(Mainnet) runtime family. The tools refuse any endpoint other than `127.0.0.1` / `localhost`.
