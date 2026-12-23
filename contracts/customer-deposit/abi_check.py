"""Compare a built contract's metadata with the ABI the deployed contract exposes.

usage: python3 abi_check.py <built metadata.json> <abi.expected.json>

Checks every constructor, message and event (selector or signature topic, args,
payable, mutates, indexed, module_path), the SCALE shape of every argument and
return type, the set of type paths, the environment and the storage layout.
Exits 1 on any difference.
"""

import json
import sys


def load(path):
    meta = json.load(open(path))
    types = {t["id"]: t["type"] for t in meta["types"]}

    def shape(type_id, seen=()):
        if type_id in seen:
            return "recursive"
        definition = types[type_id]["def"]
        kind, value = next(iter(definition.items()))
        inner = seen + (type_id,)
        if kind == "composite":
            return (kind, tuple((f.get("name"), shape(f["type"], inner)) for f in value.get("fields", [])))
        if kind == "variant":
            return (kind, tuple(
                (v["name"], v["index"], tuple((f.get("name"), shape(f["type"], inner)) for f in v.get("fields", [])))
                for v in value.get("variants", [])))
        if kind == "sequence":
            return (kind, shape(value["type"], inner))
        if kind == "array":
            return (kind, value["len"], shape(value["type"], inner))
        if kind == "tuple":
            return (kind, tuple(shape(t, inner) for t in value))
        if kind == "compact":
            return (kind, shape(value["type"], inner))
        return (kind, json.dumps(value, sort_keys=True))

    spec = meta["spec"]
    entries = {}
    for c in spec["constructors"]:
        entries["constructor " + c["label"]] = (
            c["selector"], c["payable"], [a["label"] for a in c["args"]],
            [shape(a["type"]["type"]) for a in c["args"]], shape(c["returnType"]["type"]))
    for m in spec["messages"]:
        entries["message " + m["label"]] = (
            m["selector"], m["payable"], m["mutates"], [a["label"] for a in m["args"]],
            [shape(a["type"]["type"]) for a in m["args"]], shape(m["returnType"]["type"]))
    for e in spec["events"]:
        entries["event " + e["label"]] = (
            e.get("signature_topic"), e.get("module_path"),
            [(a["label"], a["indexed"], shape(a["type"]["type"])) for a in e["args"]])
    entries["environment"] = json.dumps(spec.get("environment"), sort_keys=True)
    entries["storage"] = json.dumps(meta["storage"], sort_keys=True)
    entries["type paths"] = sorted("::".join(t["path"]) for t in types.values() if t.get("path"))
    return entries


built, expected = load(sys.argv[1]), load(sys.argv[2])
differences = sorted(k for k in built.keys() | expected.keys() if built.get(k) != expected.get(k))
for key in differences:
    print("DIFF", key)
    print("  built:   ", built.get(key))
    print("  expected:", expected.get(key))
print(f"{len(expected)} entries compared, {len(differences)} differ")
sys.exit(1 if differences else 0)
