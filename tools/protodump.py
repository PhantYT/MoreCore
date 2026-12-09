#!/usr/bin/env python3
"""Print packet layouts from data/<version>/reference/protocol.json (minecraft-data ProtoDef format).

Reference only: packet codecs in crates/morecore-protocol are written by hand and checked against this.

Examples:
  python3 -I tools/protodump.py play toClient login
  python3 -I tools/protodump.py play toServer position --versions 1.16.5,1.21.11
  python3 -I tools/protodump.py --type SpawnInfo play toClient
  python3 -I tools/protodump.py --list play toClient
"""
import argparse
import json
import os

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
VERSIONS = ["1.16.5", "1.21.4", "1.21.11"]


def fmt(t, types, indent, depth=0):
    pad = "  " * indent
    if isinstance(t, str):
        if t in types and depth < 6 and not t.startswith("packet_"):
            return t + " = " + fmt(types[t], types, indent, depth + 1).lstrip()
        return t
    kind, arg = t[0], t[1]
    if kind == "container":
        lines = ["container {"]
        for f in arg:
            name = f.get("name", "(anon)")
            lines.append(f"{pad}  {name}: {fmt(f['type'], types, indent + 1, depth)}")
        lines.append(pad + "}")
        return "\n".join(lines)
    if kind == "option":
        return "option<" + fmt(arg, types, indent, depth) + ">"
    if kind == "array":
        count = arg.get("countType") or f"count={arg.get('count')}"
        return f"array[{count}]<" + fmt(arg["type"], types, indent, depth) + ">"
    if kind == "switch":
        lines = [f"switch({arg.get('compareTo')}) {{"]
        for k, v in arg.get("fields", {}).items():
            lines.append(f"{pad}  {k} => {fmt(v, types, indent + 1, depth)}")
        if "default" in arg:
            lines.append(f"{pad}  default => {fmt(arg['default'], types, indent + 1, depth)}")
        lines.append(pad + "}")
        return "\n".join(lines)
    if kind == "mapper":
        return f"mapper<{fmt(arg['type'], types, indent, depth)}>({json.dumps(arg.get('mappings'))[:300]})"
    if kind in ("buffer", "pstring"):
        return f"{kind}({json.dumps(arg)})"
    if kind == "bitfield":
        return "bitfield(" + ", ".join(f"{b['name']}:{b['size']}" for b in arg) + ")"
    if kind == "bitflags":
        return f"bitflags({json.dumps(arg)})"
    return f"{kind}({json.dumps(arg)[:300]})"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("state")
    ap.add_argument("direction", choices=["toClient", "toServer"])
    ap.add_argument("packet", nargs="?")
    ap.add_argument("--versions", default=",".join(VERSIONS))
    ap.add_argument("--type", help="print a named type instead of a packet")
    ap.add_argument("--list", action="store_true", help="list packet names with ids")
    a = ap.parse_args()
    for v in a.versions.split(","):
        proto = json.load(open(os.path.join(ROOT, "data", v, "reference", "protocol.json")))
        sec = proto.get(a.state, {}).get(a.direction, {}).get("types", {})
        types = dict(proto["types"])
        types.update(sec)
        print(f"===== {v} =====")
        if a.list:
            mapping = sec.get("packet", [None, []])[1][0]["type"][1]["mappings"]
            for k, n in mapping.items():
                print(f"  {k}: {n}")
            continue
        if a.type:
            print(fmt(types.get(a.type, "(missing)"), types, 0))
            continue
        short = a.packet.removeprefix("packet_")
        # The packet switch maps wire names to type names (e.g. settings -> packet_common_settings).
        try:
            fields = sec["packet"][1][1]["type"][1]["fields"]
        except (KeyError, IndexError, TypeError):
            fields = {}
        name = fields.get(short, "packet_" + short)
        print(fmt(types.get(name, "(missing)"), types, 0))


if __name__ == "__main__":
    main()
