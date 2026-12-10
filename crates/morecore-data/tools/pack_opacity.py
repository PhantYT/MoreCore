"""Regenerate the scalar opacity table from the canonical Mojang runtime.

Run DumpOpacity.java as documented there, then:
  python3 crates/morecore-data/tools/pack_opacity.py opacity.tsv

A byte contains four state IDs in increasing low-to-high order. Values outside
0, 1, and 15 are rejected so a changed canonical version cannot silently lose data.
"""
import itertools
import json
from pathlib import Path
import sys


def main():
    crate = Path(__file__).resolve().parents[1]
    blocks = json.loads((crate.parents[1] / "data/1.21.11/blocks.json").read_text())
    dumped = {}
    for line in Path(sys.argv[1]).read_text().splitlines():
        _, marker, payload = line.partition("OPACITY\t")
        if not marker:
            continue
        raw_id, opacity, name, raw_state = payload.split("\t")
        state_id = int(raw_id)
        if state_id in dumped:
            raise ValueError(f"duplicate state ID {state_id}")
        props = dict(
            entry.split("=")
            for entry in raw_state.partition("[")[2].removesuffix("]").split(",")
            if entry
        )
        dumped[state_id] = (name, props, int(opacity))

    output = bytearray()
    state_id = 0
    for block in blocks:
        if state_id != block["first_state"]:
            raise ValueError(f"nonconsecutive block entry {block['name']}")
        names = [name for name, _ in block["props"]]
        for values in itertools.product(*(values for _, values in block["props"])):
            name, props, opacity = dumped.pop(state_id)
            if name != "minecraft:" + block["name"] or props != dict(zip(names, values)):
                raise ValueError(f"registry mismatch at {state_id}: {name} {props}")
            code = {0: 0, 1: 1, 15: 2}[opacity]
            if state_id % 4 == 0:
                output.append(0)
            output[-1] |= code << (2 * (state_id % 4))
            state_id += 1
    if dumped:
        raise ValueError(f"unexpected Mojang states: {len(dumped)}")
    (crate / "src/block_opacity.bin").write_bytes(output)
    print(f"packed {state_id} verified states into {len(output)} bytes")


if __name__ == "__main__":
    main()
