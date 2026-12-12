#!/usr/bin/env python3
"""MoreCore data generator.

Downloads open, generator-derived datasets for every supported Minecraft version and writes
normalized JSON into ``data/<version>/``. The Rust crate ``morecore-data`` turns these files into
lookup tables at build time, so building MoreCore never needs network access, Java or Python.

Sources (all produced from Mojang's official data generator by their maintainers):
  * PrismarineJS/minecraft-data  - packets, blocks, items, entities, sounds, particles, login packet
  * misode/mcmeta (summary tags) - block states (validation) and tags

Optional: ``--official-reports DIR`` may point to reports produced locally by the official generator
(``DIR/<version>/reports/{blocks,registries}.json``); they are then used to cross-check block states and
to emit protocol-ordered builtin registries that the open datasets do not contain.

Usage:
    python3 tools/datagen/datagen.py [--cache DIR] [--out data] [--official-reports DIR]
"""
from __future__ import annotations

import argparse
import concurrent.futures as cf
import json
import re
import sys
import urllib.request
from pathlib import Path

VERSIONS = {
    # version: (protocol, data_version)
    "1.16.5": (754, 2586),
    "1.21.4": (769, 4189),
    "1.21.11": (774, 4671),
}

MCDATA_BASE = "https://raw.githubusercontent.com/PrismarineJS/minecraft-data/master/data/"
MCMETA_BASE = "https://raw.githubusercontent.com/misode/mcmeta/{version}-summary/{path}"
MCMETA_DATA = "https://raw.githubusercontent.com/misode/mcmeta/{version}-data/data/minecraft/{path}"

MCDATA_FILES = ["blocks", "items", "entities", "protocol", "loginPacket", "sounds", "particles",
                "effects", "biomes", "enchantments", "blockCollisionShapes"]

# Registries whose tags are sent to clients by MoreCore (the ones we can number reliably).
TAG_REGISTRIES = {
    "1.16.5": ["block", "item", "fluid", "entity_type"],
    "1.21.4": ["block", "item", "fluid", "entity_type", "worldgen/biome", "damage_type", "enchantment",
               "banner_pattern", "painting_variant", "instrument"],
    "1.21.11": ["block", "item", "fluid", "entity_type", "worldgen/biome", "damage_type", "enchantment",
                "banner_pattern", "painting_variant", "instrument", "dialog", "timeline"],
}

# Fluid registry order is fixed in every supported version.
FLUIDS = ["empty", "flowing_water", "water", "flowing_lava", "lava"]


def fetch(url: str, dst: Path) -> None:
    if dst.exists() and dst.stat().st_size > 0:
        return
    dst.parent.mkdir(parents=True, exist_ok=True)
    with urllib.request.urlopen(url, timeout=120) as resp:
        data = resp.read()
    tmp = dst.with_suffix(dst.suffix + ".part")
    tmp.write_bytes(data)
    tmp.replace(dst)


def download_all(cache: Path) -> None:
    paths = json.loads(fetch_text(MCDATA_BASE + "dataPaths.json", cache / "dataPaths.json"))["pc"]
    jobs = []
    for version in VERSIONS:
        for key in MCDATA_FILES:
            rel = paths[version].get(key)
            if rel is None:
                continue
            jobs.append((f"{MCDATA_BASE}{rel}/{key}.json", cache / "mcdata" / version / f"{key}.json"))
        jobs.append((MCMETA_BASE.format(version=version, path="blocks/data.json"),
                     cache / "mcmeta" / version / "blocks.json"))
        jobs.append((MCMETA_BASE.format(version=version, path="registries/data.json"),
                     cache / "mcmeta" / version / "registries.json"))
        for reg in TAG_REGISTRIES[version]:
            jobs.append((MCMETA_BASE.format(version=version, path=f"data/tag/{reg}/data.json"),
                         cache / "mcmeta" / version / "tags" / f"{reg.replace('/', '__')}.json"))
    with cf.ThreadPoolExecutor(16) as pool:
        for future in [pool.submit(fetch, url, dst) for url, dst in jobs]:
            future.result()


def fetch_text(url: str, dst: Path) -> str:
    fetch(url, dst)
    return dst.read_text(encoding="utf-8")


def load(path: Path):
    with open(path, encoding="utf-8") as f:
        return json.load(f)


def strip_ns(name: str) -> str:
    return name[len("minecraft:"):] if name.startswith("minecraft:") else name


# --------------------------------------------------------------------------------------------
# Blocks
# --------------------------------------------------------------------------------------------

def normalize_blocks(version: str, cache: Path, official: Path | None) -> list[dict]:
    raw = sorted(load(cache / "mcdata" / version / "blocks.json"), key=lambda b: b["id"])
    meta = load(cache / "mcmeta" / version / "blocks.json")
    out = []
    next_state = 0
    for block in raw:
        meta_entry = meta.get(block["name"])
        props = []
        for st in block.get("states", []):
            if st["type"] == "bool":
                values = ["true", "false"]
            elif "values" in st:
                values = [str(v) for v in st["values"]]
            elif meta_entry is not None and st["name"] in meta_entry[0]:
                # minecraft-data omits value lists for some int properties; mcmeta has them all.
                values = list(meta_entry[0][st["name"]])
            else:
                raise SystemExit(f"{version} {block['name']}.{st['name']}: no value list")
            if len(values) != st["num_values"]:
                raise SystemExit(f"{version} {block['name']}.{st['name']}: value count mismatch")
            props.append([st["name"], values])
        # Vanilla orders properties by name; the state index is a mixed-radix number where the
        # first (alphabetically smallest) property is the most significant digit.
        if [p[0] for p in props] != sorted(p[0] for p in props):
            raise SystemExit(f"{version} {block['name']}: properties are not sorted by name")
        count = 1
        for _, values in props:
            count *= len(values)
        if block["minStateId"] != next_state or block["maxStateId"] != next_state + count - 1:
            raise SystemExit(f"{version} {block['name']}: state range mismatch")
        # Cross-check the default state against mcmeta's independent dataset.
        meta_block = meta.get(block["name"])
        if meta_block is None:
            # Older mcmeta summaries list only blocks that have properties.
            if props:
                raise SystemExit(f"{version} {block['name']}: missing in mcmeta")
            meta_block = [{}, {}]
        meta_props, meta_default = meta_block
        if sorted(meta_props.keys()) != [p[0] for p in props]:
            raise SystemExit(f"{version} {block['name']}: property names differ from mcmeta")
        index = 0
        for name, values in props:
            if meta_props[name] != values:
                raise SystemExit(f"{version} {block['name']}.{name}: value order differs from mcmeta")
            index = index * len(values) + values.index(meta_default[name])
        if block["minStateId"] + index != block["defaultState"]:
            raise SystemExit(f"{version} {block['name']}: default state mismatch")
        out.append({
            "name": block["name"],
            "id": block["id"],
            "first_state": block["minStateId"],
            "default_state": block["defaultState"],
            "props": props,
            "hardness": block.get("hardness") if block.get("hardness") is not None else -1.0,
            "resistance": block.get("resistance", 0.0),
            "diggable": bool(block.get("diggable", False)),
            "transparent": bool(block.get("transparent", False)),
            "emit_light": block.get("emitLight", 0),
            "filter_light": block.get("filterLight", 0),
            "bounding_box": block.get("boundingBox", "block"),
        })
        next_state += count
    if official is not None:
        report = official / version / "reports" / "blocks.json"
        if report.exists():
            rep = load(report)
            for b in out:
                states = rep["minecraft:" + b["name"]]["states"]
                if states[0]["id"] != b["first_state"]:
                    raise SystemExit(f"{version} {b['name']}: differs from official report")
    return out


# --------------------------------------------------------------------------------------------
# Items, entities and other registries
# --------------------------------------------------------------------------------------------

def normalize_items(version: str, cache: Path) -> list[dict]:
    raw = sorted(load(cache / "mcdata" / version / "items.json"), key=lambda i: i["id"])
    if raw[0]["id"] == 1:
        # Some minecraft-data versions omit the air item (id 0).
        raw.insert(0, {"id": 0, "name": "air", "stackSize": 64})
    for idx, item in enumerate(raw):
        if item["id"] != idx:
            raise SystemExit(f"{version}: item ids are not dense at {item['name']}")
    return [{"name": i["name"], "id": i["id"], "stack_size": i.get("stackSize", 64)} for i in raw]


def normalize_entities(version: str, cache: Path) -> list[dict]:
    raw = sorted(load(cache / "mcdata" / version / "entities.json"), key=lambda e: e["id"])
    for idx, ent in enumerate(raw):
        if ent["id"] != idx:
            raise SystemExit(f"{version}: entity ids are not dense at {ent['name']}")
    return [{"name": e["name"], "id": e["id"], "width": e.get("width", 0.0), "height": e.get("height", 0.0),
             "category": e.get("type", "other")} for e in raw]


def dense_names(entries: list[dict], what: str, version: str, name_key: str = "name") -> list[str]:
    entries = sorted(entries, key=lambda e: e["id"])
    names = []
    for idx, e in enumerate(entries):
        if e["id"] != idx:
            raise SystemExit(f"{version}: {what} ids are not dense at {e[name_key]}")
        names.append(e[name_key])
    return names


def id_pairs(entries: list[dict], *, offset: int = 0, rename=None) -> list[list]:
    """Returns sorted [id, name] pairs for registries that may be sparse (legacy numeric ids)."""
    out = []
    for e in sorted(entries, key=lambda e: e["id"]):
        name = rename(e["name"]) if rename else e["name"]
        out.append([e["id"] + offset, name])
    ids = [i for i, _ in out]
    if len(set(ids)) != len(ids) or min(ids) < 0:
        raise SystemExit("duplicate or negative registry ids")
    return out


def snake_case(name: str) -> str:
    return re.sub(r"(?<!^)(?=[A-Z])", "_", name).lower()


def mapper_names(mapper) -> list[str]:
    mappings = mapper[1]["mappings"]
    ordered = sorted(mappings.items(), key=lambda kv: int(kv[0], 0))
    for idx, (k, _) in enumerate(ordered):
        if int(k, 0) != idx:
            raise SystemExit("mapper ids are not dense")
    return [v for _, v in ordered]


def find_mapper(node, key_hint: str):
    """Finds the first mapper inside a protocol type definition."""
    if isinstance(node, list):
        if len(node) == 2 and node[0] == "mapper":
            return node
        for child in node:
            found = find_mapper(child, key_hint)
            if found is not None:
                return found
    elif isinstance(node, dict):
        for child in node.values():
            found = find_mapper(child, key_hint)
            if found is not None:
                return found
    return None


# Supported menus with IDs taken from each version's official --reports registry dump.
# minecraft-data's windows list does not contain modern numeric registry IDs.
SUPPORTED_MENUS = {
    "1.16.5": [[2, "generic_9x3"], [5, "generic_9x6"], [11, "crafting"], [13, "furnace"]],
    "1.21.4": [[2, "generic_9x3"], [5, "generic_9x6"], [12, "crafting"], [14, "furnace"]],
    "1.21.11": [[2, "generic_9x3"], [5, "generic_9x6"], [12, "crafting"], [14, "furnace"]],
}


def normalize_registries(version: str, cache: Path, blocks, items, entities) -> dict:
    proto = load(cache / "mcdata" / version / "protocol.json")
    types = proto["types"]
    def dense(names: list[str]) -> list[list]:
        return [[i, n] for i, n in enumerate(names)]

    regs: dict[str, list[list]] = {
        "block": dense([b["name"] for b in blocks]),
        "item": dense([i["name"] for i in items]),
        "entity_type": dense([e["name"] for e in entities]),
        "fluid": dense(FLUIDS),
        "menu": SUPPORTED_MENUS[version],
    }
    sounds = load(cache / "mcdata" / version / "sounds.json")
    # minecraft-data stores 1.19.3+ sound ids as encoded on the wire (registry id + 1).
    sound_offset = -1 if min(e["id"] for e in sounds) == 1 and version != "1.16.5" else 0
    regs["sound_event"] = id_pairs(sounds, offset=sound_offset)
    regs["mob_effect"] = id_pairs(load(cache / "mcdata" / version / "effects.json"), rename=snake_case)
    regs["particle_type"] = dense(dense_names(load(cache / "mcdata" / version / "particles.json"),
                                              "particle", version))
    if version == "1.16.5":
        regs["enchantment"] = id_pairs(load(cache / "mcdata" / version / "enchantments.json"))
        regs["biome"] = id_pairs(load(cache / "mcdata" / version / "biomes.json"))
    if "SlotComponentType" in types:
        regs["data_component_type"] = dense(mapper_names(types["SlotComponentType"]))
    # Entity metadata serializers (not a registry, but numbered on the wire).
    meta_entry = types.get("entityMetadataEntry")
    if meta_entry is not None:
        m = find_mapper(meta_entry, "type")
        if m is not None:
            regs["entity_data_serializer"] = dense(mapper_names(m))
    elif "entityMetadataItem" in types:
        regs["entity_data_serializer"] = dense(legacy_serializer_names(types["entityMetadataItem"]))
    # Command argument parsers (numbered since 1.19; 1.16.5 sends parser identifiers).
    node = types.get("command_node")
    if node is not None:
        parsers = find_named_mapper(node, "parser")
        if parsers is not None:
            regs["command_argument_type"] = dense([strip_ns(n) for n in mapper_names(parsers)])
    return regs


# 1.16.5 numbers metadata serializers in a switch without names; vanilla's registration order gives
# the names. Each entry is checked against the wire type minecraft-data lists for that id.
LEGACY_SERIALIZERS = [
    ("byte", "i8"), ("int", "varint"), ("float", "f32"), ("string", "string"),
    ("component", "string"), ("optional_component", ["option", "string"]), ("item_stack", "slot"),
    ("boolean", "bool"), ("rotations", None), ("block_pos", "position"),
    ("optional_block_pos", ["option", "position"]), ("direction", "varint"),
    ("optional_uuid", ["option", "UUID"]), ("optional_block_state", "varint"), ("compound_tag", "nbt"),
    ("particle", "particle"), ("villager_data", None), ("optional_unsigned_int", "optvarint"),
    ("pose", "varint"),
]


def legacy_serializer_names(item) -> list[str]:
    fields = item[1]["fields"]
    if len(fields) != len(LEGACY_SERIALIZERS):
        raise SystemExit("unexpected number of 1.16.5 metadata serializers")
    for idx, (name, wire) in enumerate(LEGACY_SERIALIZERS):
        if wire is not None and fields[str(idx)] != wire:
            raise SystemExit(f"1.16.5 metadata serializer {idx} ({name}) has wire type {fields[str(idx)]}")
    return [name for name, _ in LEGACY_SERIALIZERS]


def find_named_mapper(node, field: str):
    """Finds the mapper of the first container field called `field`."""
    if isinstance(node, list):
        if len(node) == 2 and node[0] == "container":
            for f in node[1]:
                t = f.get("type")
                if f.get("name") == field and isinstance(t, list) and t and t[0] == "mapper":
                    return t
        for child in node:
            found = find_named_mapper(child, field)
            if found is not None:
                return found
    elif isinstance(node, dict):
        for child in node.values():
            found = find_named_mapper(child, field)
            if found is not None:
                return found
    return None


# --------------------------------------------------------------------------------------------
# Packets
# --------------------------------------------------------------------------------------------

STATE_NAMES = {"handshaking": "handshake", "status": "status", "login": "login",
               "configuration": "configuration", "play": "play"}


def normalize_packets(version: str, cache: Path) -> dict:
    proto = load(cache / "mcdata" / version / "protocol.json")
    out = {}
    for state, ours in STATE_NAMES.items():
        if state not in proto:
            continue
        out[ours] = {}
        for direction, key in (("toServer", "serverbound"), ("toClient", "clientbound")):
            packet_type = proto[state][direction]["types"].get("packet")
            if packet_type is None:
                out[ours][key] = []
                continue
            mapping = packet_type[1][0]["type"][1]["mappings"]
            ordered = sorted(mapping.items(), key=lambda kv: int(kv[0], 16))
            names = []
            for idx, (k, v) in enumerate(ordered):
                if v == "legacy_server_list_ping":
                    continue  # pre-1.7 ping (0xFE) is handled before framing
                if int(k, 16) != idx:
                    raise SystemExit(f"{version} {state} {direction}: packet ids not dense")
                names.append(v)
            out[ours][key] = names
    return out


# --------------------------------------------------------------------------------------------
# Registry data (configuration phase) and the 1.16.5 dimension codec
# --------------------------------------------------------------------------------------------

# Datapack-only fields that are not part of the network codec of synced registries.
FILE_ONLY_FIELDS = {"minecraft:worldgen/biome": {"features", "carvers", "spawners", "spawn_costs"}}


def typed_from_json(value, hint=None):
    """Converts datapack JSON into prismarine-style typed NBT.

    ``hint`` is a typed value captured from a vanilla server; when its shape matches it decides the
    exact tag types. Otherwise types are inferred. Vanilla's NBT codecs accept any numeric tag for
    numeric fields and bytes for booleans, so inference is safe for decoding on the client."""
    if isinstance(value, bool):
        return {"type": "byte", "value": 1 if value else 0}
    if isinstance(value, dict):
        sub_hints = hint["value"] if hint and hint.get("type") == "compound" else {}
        return {"type": "compound",
                "value": {k: typed_from_json(v, sub_hints.get(k)) for k, v in value.items()}}
    if isinstance(value, list):
        elem_hint = None
        if hint and hint.get("type") == "list" and hint["value"]["value"]:
            elem_hint = {"type": hint["value"]["type"], "value": hint["value"]["value"][0]}
        items = [typed_from_json(v, elem_hint) for v in value]
        if not items:
            return {"type": "list", "value": {"type": "end", "value": []}}
        kinds = {i["type"] for i in items}
        if len(kinds) > 1:
            numeric = {"byte", "short", "int", "long", "float", "double"}
            if kinds <= numeric:
                kind = "double" if kinds & {"float", "double"} else "long" if "long" in kinds else "int"
                items = [{"type": kind, "value": float(i["value"]) if kind == "double" else int(i["value"])}
                         for i in items]
                kinds = {kind}
            else:
                raise SystemExit(f"heterogeneous list: {kinds}")
        return {"type": "list", "value": {"type": kinds.pop(), "value": [i["value"] for i in items]}}
    if isinstance(value, int):
        if hint and hint.get("type") in ("byte", "short", "int", "long"):
            return {"type": hint["type"], "value": value}
        if hint and hint.get("type") in ("float", "double"):
            return {"type": hint["type"], "value": float(value)}
        return {"type": "int" if -2**31 <= value < 2**31 else "long", "value": value}
    if isinstance(value, float):
        if hint and hint.get("type") in ("float", "double"):
            return {"type": hint["type"], "value": value}
        return {"type": "double", "value": value}
    if isinstance(value, str):
        return {"type": "string", "value": value}
    raise SystemExit(f"unsupported JSON value {value!r}")


def normalize_synced_registries(version: str, cache: Path):
    login = load(cache / "mcdata" / version / "loginPacket.json")
    if version == "1.16.5":
        return {"dimension_codec": login["dimensionCodec"], "dimension": login["dimension"]}
    data_paths = load(cache / "dataPaths.json")["pc"]
    capture_is_exact = data_paths[version]["loginPacket"] == f"pc/{version}"
    codec = login["dimensionCodec"]
    summary = load(cache / "mcmeta" / version / "registries.json")
    order = list(codec.keys())
    registries = {}
    for reg_name, packet in codec.items():
        if packet["id"] != reg_name:
            raise SystemExit(f"{version}: registry id mismatch {reg_name}")
        captured = {e["key"]: e.get("value") for e in packet["entries"]}
        # Vanilla sends synced registry entries sorted by id; mcmeta's summary is authoritative
        # for the entry list (the captured login packet may lag behind by a minor version).
        short = strip_ns(reg_name)
        keys = ["minecraft:" + k for k in summary[short]]
        if keys != sorted(keys):
            raise SystemExit(f"{version}: {reg_name} summary not sorted")
        entries = []
        for key in keys:
            if capture_is_exact and key in captured:
                nbt = captured[key]
            else:
                # Rebuild from the exact version's datapack JSON (network format may differ from
                # the captured older version, e.g. biome music became a weighted list in 1.21.4).
                path = f"{short}/{strip_ns(key)}.json"
                raw = json.loads(fetch_text(MCMETA_DATA.format(version=version, path=path),
                                            cache / "mcmeta" / version / "data" / path))
                for field in FILE_ONLY_FIELDS.get(reg_name, ()):
                    raw.pop(field, None)
                nbt = typed_from_json(raw, captured.get(key))
            entries.append({"key": key, "nbt": nbt})
        registries[reg_name] = entries
    return {"order": order, "registries": registries,
            "source": "captured" if capture_is_exact else "datapack-json"}


# --------------------------------------------------------------------------------------------
# Tags
# --------------------------------------------------------------------------------------------

def normalize_tags(version: str, cache: Path) -> dict:
    out = {}
    for reg in TAG_REGISTRIES[version]:
        raw = load(cache / "mcmeta" / version / "tags" / f"{reg.replace('/', '__')}.json")
        resolved: dict[str, list[str]] = {}

        def resolve(tag: str, stack: tuple[str, ...] = ()) -> list[str]:
            if tag in resolved:
                return resolved[tag]
            if tag in stack:
                raise SystemExit(f"{version}: tag cycle {reg} {tag}")
            entries: list[str] = []
            for value in raw[tag]["values"]:
                required = True
                if isinstance(value, dict):
                    required = value.get("required", True)
                    value = value["id"]
                if value.startswith("#"):
                    inner = strip_ns(value[1:])
                    if inner not in raw:
                        if required:
                            raise SystemExit(f"{version}: missing tag {reg} {inner}")
                        continue
                    entries.extend(resolve(inner, stack + (tag,)))
                else:
                    entries.append(strip_ns(value))
            seen = set()
            unique = [e for e in entries if not (e in seen or seen.add(e))]
            resolved[tag] = unique
            return unique

        for tag in sorted(raw):
            resolve(tag)
        key = "worldgen/biome" if reg == "worldgen/biome" else reg
        out[key] = {t: resolved[t] for t in sorted(resolved)}
    return out


def write_json(path: Path, data, *, one_per_line: bool = False) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        if one_per_line and isinstance(data, list):
            f.write("[\n")
            for i, item in enumerate(data):
                f.write(json.dumps(item, ensure_ascii=False, separators=(",", ":")))
                f.write(",\n" if i + 1 < len(data) else "\n")
            f.write("]\n")
        else:
            json.dump(data, f, ensure_ascii=False, separators=(",", ":"))
            f.write("\n")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    root = Path(__file__).resolve().parents[2]
    parser.add_argument("--cache", type=Path, default=root / "target" / "datagen-cache")
    parser.add_argument("--out", type=Path, default=root / "data")
    parser.add_argument("--official-reports", type=Path, default=None)
    parser.add_argument("--offline", action="store_true", help="use only the cache, never download")
    args = parser.parse_args()

    if not args.offline:
        download_all(args.cache)

    for version, (protocol, data_version) in VERSIONS.items():
        out = args.out / version
        blocks = normalize_blocks(version, args.cache, args.official_reports)
        items = normalize_items(version, args.cache)
        entities = normalize_entities(version, args.cache)
        write_json(out / "version.json", {"name": version, "protocol": protocol, "data_version": data_version})
        write_json(out / "blocks.json", blocks, one_per_line=True)
        write_json(out / "items.json", items, one_per_line=True)
        write_json(out / "entities.json", entities, one_per_line=True)
        write_json(out / "registries.json", normalize_registries(version, args.cache, blocks, items, entities))
        write_json(out / "packets.json", normalize_packets(version, args.cache))
        write_json(out / "synced_registries.json", normalize_synced_registries(version, args.cache))
        write_json(out / "tags.json", normalize_tags(version, args.cache))
        # Full packet layouts for humans and agents implementing packets (not used by the build).
        write_json(out / "reference" / "protocol.json", load(args.cache / "mcdata" / version / "protocol.json"))
        states = blocks[-1]["first_state"]
        n = 1
        for _, values in blocks[-1]["props"]:
            n *= len(values)
        print(f"{version}: {len(blocks)} blocks, {states + n} states, {len(items)} items, "
              f"{len(entities)} entities")
    return 0


if __name__ == "__main__":
    sys.exit(main())
