#!/usr/bin/env python3
"""Inspect a built runtime: the hash of the bytes set_code submits, its version, its host imports,
and whether it embeds a given dac.wasm."""
import argparse
import hashlib
import json
import sys

WASM_MAGIC = b"\x00asm"
IMPORT_SECTION = 2
CUSTOM_SECTION = 0
EXTERNAL_KIND_FUNCTION = 0
RUNTIME_VERSION_SECTION = "runtime_version"


def leb128(data, pos):
    result = shift = 0
    while True:
        byte = data[pos]
        pos += 1
        result |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return result, pos
        shift += 7


def name(data, pos):
    length, pos = leb128(data, pos)
    return data[pos:pos + length].decode(), pos + length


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


def sections(wasm):
    if wasm[:4] != WASM_MAGIC:
        sys.exit("not a wasm module")
    pos = 8
    while pos < len(wasm):
        section_id = wasm[pos]
        size, pos = leb128(wasm, pos + 1)
        yield section_id, wasm[pos:pos + size]
        pos += size


def function_imports(body):
    count, pos = leb128(body, 0)
    imports = []
    for _ in range(count):
        module, pos = name(body, pos)
        field, pos = name(body, pos)
        kind = body[pos]
        pos += 1
        if kind == EXTERNAL_KIND_FUNCTION:
            _, pos = leb128(body, pos)
            imports.append(f"{module}.{field}")
        elif kind == 1:  # table: elemtype + limits
            pos += 1
            flags, pos = leb128(body, pos + 0)
            _, pos = leb128(body, pos)
            if flags & 1:
                _, pos = leb128(body, pos)
        elif kind == 2:  # memory: limits
            flags, pos = leb128(body, pos)
            _, pos = leb128(body, pos)
            if flags & 1:
                _, pos = leb128(body, pos)
        elif kind == 3:  # global: valtype + mutability
            pos += 2
    return sorted(imports)


def runtime_version(body):
    section, pos = name(body, 0)
    if section != RUNTIME_VERSION_SECTION:
        return None
    data = body[pos:]
    p = 0
    length, p = compact(data, p)
    spec_name = data[p:p + length].decode()
    p += length
    length, p = compact(data, p)
    impl_name = data[p:p + length].decode()
    p += length
    authoring = int.from_bytes(data[p:p + 4], "little")
    spec_version = int.from_bytes(data[p + 4:p + 8], "little")
    return {"spec_name": spec_name, "impl_name": impl_name, "authoring_version": authoring,
            "spec_version": spec_version}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--submitted", required=True, help="the exact bytes set_code submits")
    parser.add_argument("--compact", required=True, help="the uncompressed compact wasm of the same build")
    parser.add_argument("--dac-wasm", required=True, help="the dac.wasm the runtime must embed")
    parser.add_argument("--expect-dac-sha256", help="fail unless the dac.wasm has this sha256")
    args = parser.parse_args()

    submitted = open(args.submitted, "rb").read()
    wasm = open(args.compact, "rb").read()
    dac = open(args.dac_wasm, "rb").read()

    imports, version = [], None
    for section_id, body in sections(wasm):
        if section_id == IMPORT_SECTION:
            imports = function_imports(body)
        elif section_id == CUSTOM_SECTION and version is None:
            version = runtime_version(body)

    dac_sha256 = hashlib.sha256(dac).hexdigest()
    report = {
        "submitted_bytes": len(submitted),
        "submitted_blake2_256": "0x" + hashlib.blake2b(submitted, digest_size=32).hexdigest(),
        "runtime_version": version,
        "function_imports": imports,
        "dac_wasm_sha256": dac_sha256,
        "dac_wasm_embedded": dac in wasm,
    }
    print(json.dumps(report, indent=1))
    if not report["dac_wasm_embedded"]:
        sys.exit("FAIL: the runtime does not embed this dac.wasm")
    if args.expect_dac_sha256 and dac_sha256 != args.expect_dac_sha256:
        sys.exit(f"FAIL: dac.wasm sha256 {dac_sha256} != expected {args.expect_dac_sha256}")


if __name__ == "__main__":
    main()
