#!/usr/bin/env python3
"""Facts about a built cere runtime, used by build-mainnet-runtime.yaml.

  info --wasm <compressed> --code <decompressed>
      key=value lines: the version Core_version returns (the runtime_version custom section, with its APIs from
      the runtime_apis sections), sha256, blake2-256 (the code hash authorize_upgrade takes) and size of the
      compressed blob.
  equivalent --plain-code <wasm> --try-code <wasm> --plain-meta <json> --try-meta <json>
      exits non-zero unless the try-runtime build matches the plain one: equal versions, runtime APIs differing
      exactly by TryRuntime, and equal metadata apart from System.Version, which must decode to each wasm's own
      version. The metadata is `subwasm meta --format json`.
"""
import argparse
import hashlib
import json
import sys

WASM_MAGIC = b"\x00asm"
CUSTOM_SECTION = 0
RUNTIME_VERSION_SECTION = b"runtime_version"
RUNTIME_APIS_SECTION = b"runtime_apis"
API_RECORD = 12
TRY_RUNTIME_API_ID = hashlib.blake2b(b"TryRuntime", digest_size=8).digest()


def leb128(data, pos):
    result = shift = 0
    while True:
        byte = data[pos]
        pos += 1
        result |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return result, pos
        shift += 7


def compact(data, pos):
    mode = data[pos] & 3
    if mode == 0:
        return data[pos] >> 2, pos + 1
    if mode == 1:
        return int.from_bytes(data[pos:pos + 2], "little") >> 2, pos + 2
    if mode == 2:
        return int.from_bytes(data[pos:pos + 4], "little") >> 2, pos + 4
    n = (data[pos] >> 2) + 4
    return int.from_bytes(data[pos + 1:pos + 1 + n], "little"), pos + 1 + n


def custom_sections(code, wanted):
    if code[:4] != WASM_MAGIC:
        sys.exit("not a decompressed wasm module")
    found = []
    pos = 8
    while pos < len(code):
        section_id = code[pos]
        size, pos = leb128(code, pos + 1)
        end = pos + size
        if section_id == CUSTOM_SECTION:
            length, p = leb128(code, pos)
            if code[p:p + length] == wanted:
                found.append(code[p + length:end])
        pos = end
    return found


def version_of(code):
    """The RuntimeVersion Core_version returns: the runtime_version section with the runtime_apis records."""
    sections = custom_sections(code, RUNTIME_VERSION_SECTION)
    if len(sections) != 1:
        sys.exit(f"expected one runtime_version custom section, found {len(sections)}")
    version = decode_version(sections[0])
    if version["apis"]:
        sys.exit("runtime_version section unexpectedly lists APIs")
    records = b"".join(custom_sections(code, RUNTIME_APIS_SECTION))
    if not records or len(records) % API_RECORD:
        sys.exit("runtime_apis sections missing or malformed")
    version["apis"] = [
        (records[i:i + 8], int.from_bytes(records[i + 8:i + 12], "little"))
        for i in range(0, len(records), API_RECORD)
    ]
    return version


def decode_version(data):
    u32 = lambda p: int.from_bytes(data[p:p + 4], "little")
    length, p = compact(data, 0)
    spec_name = data[p:p + length].decode()
    p += length
    length, p = compact(data, p)
    impl_name = data[p:p + length].decode()
    p += length
    authoring, spec, impl_ = u32(p), u32(p + 4), u32(p + 8)
    count, p = compact(data, p + 12)
    apis = []
    for _ in range(count):
        apis.append((data[p:p + 8], u32(p + 8)))
        p += 12
    transaction, state = u32(p), data[p + 4]
    if p + 5 != len(data):
        sys.exit("runtime_version section has trailing bytes")
    return {
        "spec_name": spec_name,
        "impl_name": impl_name,
        "spec_version": spec,
        "impl_version": impl_,
        "authoring_version": authoring,
        "transaction_version": transaction,
        "state_version": state,
        "apis": apis,
    }


def info(args):
    wasm = open(args.wasm, "rb").read()
    version = version_of(open(args.code, "rb").read())
    for key, value in version.items():
        if key == "apis":
            print(f"apis={len(value)}")
        else:
            print(f"{key}={value}")
    print(f"sha256={hashlib.sha256(wasm).hexdigest()}")
    print(f"blake2_256=0x{hashlib.blake2b(wasm, digest_size=32).hexdigest()}")
    print(f"size={len(wasm)}")


def system_version_constant(meta):
    for pallet in meta["V14"]["pallets"]:
        if pallet["name"] == "System":
            for constant in pallet["constants"]:
                if constant["name"] == "Version":
                    return constant
    sys.exit("System.Version not found in the metadata")


def equivalent(args):
    failures = []
    plain = version_of(open(args.plain_code, "rb").read())
    try_ = version_of(open(args.try_code, "rb").read())
    for key in plain:
        if key != "apis" and plain[key] != try_[key]:
            failures.append(f"{key}: plain {plain[key]} != try {try_[key]}")
    extra = set(try_["apis"]) - set(plain["apis"])
    missing = set(plain["apis"]) - set(try_["apis"])
    if missing or [api_id for api_id, _ in extra] != [TRY_RUNTIME_API_ID]:
        failures.append(
            f"runtime APIs: try adds {sorted(a.hex() for a, _ in extra)}, lacks "
            f"{sorted(a.hex() for a, _ in missing)}; expected exactly TryRuntime {TRY_RUNTIME_API_ID.hex()}"
        )

    metas = []
    for path, version, label in ((args.plain_meta, plain, "plain"), (args.try_meta, try_, "try")):
        meta = json.load(open(path))
        constant = system_version_constant(meta)
        declared = decode_version(bytes(constant["value"]))
        declared["apis"] = sorted(declared["apis"])
        if declared != dict(version, apis=sorted(version["apis"])):
            failures.append(f"{label}: System.Version is not the wasm's own version")
        constant["value"] = []
        metas.append(meta)
    if metas[0] != metas[1]:
        for key in metas[0]["V14"]:
            if metas[0]["V14"][key] != metas[1]["V14"].get(key):
                failures.append(f"metadata '{key}' differs beyond System.Version")

    for failure in failures:
        print(f"FAIL {failure}")
    if failures:
        sys.exit(1)
    print(
        f"equivalent: versions equal (spec {plain['spec_version']}, tx {plain['transaction_version']}); "
        f"APIs differ exactly by TryRuntime ({len(plain['apis'])} vs {len(try_['apis'])}); "
        "metadata identical apart from System.Version"
    )


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(required=True)
    p = sub.add_parser("info")
    p.add_argument("--wasm", required=True)
    p.add_argument("--code", required=True)
    p.set_defaults(func=info)
    p = sub.add_parser("equivalent")
    for name in ("--plain-code", "--try-code", "--plain-meta", "--try-meta"):
        p.add_argument(name, required=True)
    p.set_defaults(func=equivalent)
    args = parser.parse_args()
    args.func(args)


if __name__ == "__main__":
    main()
