"""Regenerate the packed light-face classes and edge occlusion table.

Run DumpLightFaces.java as documented there, then:
  python3 crates/morecore-data/tools/pack_light_faces.py light-faces.tsv
"""
import itertools
import json
from pathlib import Path
import sys


def main():
    crate = Path(__file__).resolve().parents[1]
    blocks = json.loads((crate.parents[1] / "data/1.21.11/blocks.json").read_text())
    states = {}
    pairs = {}
    for line in Path(sys.argv[1]).read_text().splitlines():
        _, marker, payload = line.partition("FACE\t")
        if marker:
            state, group, name, raw = payload.split("\t")
            state = int(state)
            if state in states:
                raise ValueError(f"duplicate state ID {state}")
            props = dict(
                entry.split("=")
                for entry in raw.partition("[")[2].removesuffix("]").split(",")
                if entry
            )
            states[state] = (name, props, int(group))
        else:
            _, marker, payload = line.partition("PAIR\t")
            if marker:
                d, a, b, occludes = map(int, payload.split("\t"))
                if (d, a, b) in pairs or occludes not in (0, 1):
                    raise ValueError(f"invalid edge {d},{a},{b}")
                pairs[d, a, b] = occludes

    group_count = max(group for _, _, group in states.values()) + 1
    if not 1 <= group_count <= 64:
        raise ValueError(f"unsupported number of face classes {group_count}")
    valid = range(group_count)
    if {group for _, _, group in states.values()} != set(valid):
        raise ValueError("state shape classes are not contiguous")

    # One-byte class-count header then six low-to-high bits per canonical state.
    state_data = bytearray((len(states) * 6 + 7) // 8)
    state_id = 0
    for block in blocks:
        if state_id != block["first_state"]:
            raise ValueError(f"nonconsecutive block entry {block['name']}")
        names = [name for name, _ in block["props"]]
        for values in itertools.product(*(values for _, values in block["props"])):
            name, props, group = states.pop(state_id)
            if name != "minecraft:" + block["name"] or props != dict(zip(names, values)):
                raise ValueError(f"registry mismatch at {state_id}: {name} {props}")
            offset, shift = divmod(state_id * 6, 8)
            state_data[offset] |= (group << shift) & 255
            if shift > 2:
                state_data[offset + 1] |= group >> (8 - shift)
            state_id += 1
    if states:
        raise ValueError(f"unexpected Mojang states: {len(states)}")

    # One bit per direction/source/destination triple in that order.
    pair_count = 6 * group_count ** 2
    if len(pairs) != pair_count:
        raise ValueError(f"wrong number of pairs: {len(pairs)}")
    pair_data = bytearray((pair_count + 7) // 8)
    for i, (d, a, b) in enumerate(itertools.product(range(6), valid, valid)):
        occludes = pairs[d, a, b]
        if (a == b == 0 and occludes) or occludes != pairs[d ^ 1, b, a]:
            raise ValueError(f"inconsistent edge {d},{a},{b}")
        pair_data[i // 8] |= occludes << (i % 8)
    data = bytes([group_count]) + state_data + pair_data
    (crate / "src/block_light_faces.bin").write_bytes(data)
    print(f"packed {state_id} verified states, {group_count} classes and {pair_count} vanilla pairs into {len(data)} bytes")


if __name__ == "__main__":
    main()
