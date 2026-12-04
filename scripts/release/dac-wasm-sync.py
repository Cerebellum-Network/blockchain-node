#!/usr/bin/env python3
"""Checks that the runtime and the ddc-node build carry the same dac.wasm.

Runtime side: the ddc-dac-host commit that blockchain-node's Cargo.lock resolves at --runtime-ref,
and its src/dac.wasm (include_bytes! into the runtime, so that file is the embedded payload).
Node side: the ddc-dac module version that ddc-node's go.mod selects at --node-ref (a replace
directive wins over require), and wasm/dac.wasm at that version.

Prints both pins and both sha256 values and exits 1 unless they are equal. With --runtime-blob it
also requires the runtime side's dac.wasm bytes to be present in that built runtime (a compressed
or plain wasm), so a stale build cannot pass on a correct lock.

Read-only: it fetches files with `gh api` and changes nothing.
"""
import argparse
import hashlib
import re
import subprocess
import sys

RUNTIME_REPO = "Cerebellum-Network/blockchain-node"
NODE_REPO = "Cerebellum-Network/ddc-node"
DAC_HOST_REPO = "Cerebellum-Network/ddc-dac-host"
DAC_HOST_PACKAGE = "ddc-dac-host"
DAC_HOST_WASM = "src/dac.wasm"
DAC_MODULE = "cerebellum-network/ddc-dac"
DAC_MODULE_WASM = "wasm/dac.wasm"
ZSTD_PREFIX = bytes.fromhex("52bc537646db8e05")
WASM_MAGIC = b"\x00asm"
PSEUDO_VERSION_SHA = re.compile(r"-([0-9a-f]{12})(\+incompatible)?$")


def fail(message):
    print(f"FAIL: {message}", file=sys.stderr)
    sys.exit(1)


def fetch(repo, path, ref):
    result = subprocess.run(
        ["gh", "api", "-H", "Accept: application/vnd.github.raw", f"repos/{repo}/contents/{path}?ref={ref}"],
        capture_output=True,
    )
    if result.returncode != 0:
        fail(f"cannot read {repo}/{path} at {ref}: {result.stderr.decode().strip()}")
    return result.stdout


def resolve_commit(repo, ref):
    result = subprocess.run(["gh", "api", f"repos/{repo}/commits/{ref}", "-q", ".sha"], capture_output=True)
    if result.returncode != 0:
        fail(f"cannot resolve {repo}@{ref}: {result.stderr.decode().strip()}")
    return result.stdout.decode().strip()


def dac_host_rev(lock):
    sources = re.findall(r'\[\[package\]\]\nname = "' + DAC_HOST_PACKAGE + r'"\nversion = "[^"]*"\nsource = "([^"]*)"', lock)
    if len(sources) != 1:
        fail(f"Cargo.lock holds {len(sources)} {DAC_HOST_PACKAGE} packages, expected 1")
    source = sources[0]
    if "#" not in source:
        fail(f"{DAC_HOST_PACKAGE} source has no commit: {source}")
    return source, source.rsplit("#", 1)[1]


def dac_module_pin(go_mod):
    replaced = re.search(r"^\s*(?:replace\s+)?" + re.escape(DAC_MODULE) + r"(?:\s+v\S+)?\s+=>\s+(\S+)(?:\s+(\S+))?\s*$", go_mod, re.M)
    if replaced:
        target, version = replaced.group(1), replaced.group(2)
        if version is None:
            fail(f"{DAC_MODULE} is replaced by a local path: {target}")
    else:
        required = re.search(r"^\s*(?:require\s+)?" + re.escape(DAC_MODULE) + r"\s+(v\S+)", go_mod, re.M)
        if not required:
            fail(f"go.mod does not require {DAC_MODULE}")
        target, version = DAC_MODULE, required.group(1)
    parts = target.split("/")
    if parts[0] == "github.com":
        parts = parts[1:]
    if len(parts) < 2:
        fail(f"cannot map module {target} to a repository")
    repo = f"{parts[0]}/{parts[1]}"
    pseudo = PSEUDO_VERSION_SHA.search(version)
    ref = pseudo.group(1) if pseudo and version.count("-") >= 2 else version
    return repo, version, ref


def runtime_wasm(blob):
    if blob.startswith(ZSTD_PREFIX):
        result = subprocess.run(["zstd", "-d", "-c"], input=blob[len(ZSTD_PREFIX):], capture_output=True)
        if result.returncode != 0:
            fail(f"runtime blob does not decompress: {result.stderr.decode().strip()}")
        blob = result.stdout
    if not blob.startswith(WASM_MAGIC):
        fail("runtime blob is not a wasm module")
    return blob


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--runtime-ref", required=True, help=f"a ref of {RUNTIME_REPO}")
    parser.add_argument("--node-ref", required=True, help=f"a ref of {NODE_REPO}")
    parser.add_argument("--runtime-blob", help="a built runtime that must embed the runtime side's dac.wasm")
    args = parser.parse_args()

    runtime_commit = resolve_commit(RUNTIME_REPO, args.runtime_ref)
    source, rev = dac_host_rev(fetch(RUNTIME_REPO, "Cargo.lock", runtime_commit).decode())
    runtime_dac = fetch(DAC_HOST_REPO, DAC_HOST_WASM, rev)

    node_commit = resolve_commit(NODE_REPO, args.node_ref)
    module_repo, version, module_ref = dac_module_pin(fetch(NODE_REPO, "go.mod", node_commit).decode())
    node_dac = fetch(module_repo, DAC_MODULE_WASM, module_ref)

    runtime_sha = hashlib.sha256(runtime_dac).hexdigest()
    node_sha = hashlib.sha256(node_dac).hexdigest()
    print(f"runtime {RUNTIME_REPO}@{runtime_commit}")
    print(f"  {DAC_HOST_PACKAGE} {source}")
    print(f"  {DAC_HOST_WASM} sha256 {runtime_sha}")
    print(f"node    {NODE_REPO}@{node_commit}")
    print(f"  {DAC_MODULE} {version} ({module_repo}@{module_ref})")
    print(f"  {DAC_MODULE_WASM} sha256 {node_sha}")

    if args.runtime_blob:
        wasm = runtime_wasm(open(args.runtime_blob, "rb").read())
        if runtime_dac not in wasm:
            fail(f"{args.runtime_blob} does not embed the dac.wasm of {DAC_HOST_PACKAGE}@{rev}")
        print(f"blob    {args.runtime_blob} embeds it")

    if runtime_sha != node_sha:
        fail("the runtime and the node carry different dac.wasm")
    print("OK: same dac.wasm")


if __name__ == "__main__":
    main()
