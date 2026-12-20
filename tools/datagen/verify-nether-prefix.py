"""Read-only contract for the fixed 1.21.11 detached Nether raster."""

import argparse
from functools import lru_cache
import json
from pathlib import Path
import re
import sys


CATALOG = Path(__file__).resolve().parents[2] / "data" / "1.21.11"
HEADER = b"morecore-nether-prefix-v1\tminecraft:the_nether\t1.21.11\t0\t0\t-16\t0\t128\t9\n"
FOOTER = b"end\t294912\t4608\n"
BLOCK = re.compile(rb"minecraft:([a-z0-9_]+)(?:\[([a-z0-9_=,]+)\])?\n")
BIOME = re.compile(rb"minecraft:[a-z0-9_]+\n")
MAX_LINE = 4096


def catalog_validator():
    blocks = {
        row["name"]: [(prop, set(values)) for prop, values in row["props"]]
        for row in json.loads((CATALOG / "blocks.json").read_text(encoding="utf-8"))
    }
    synced = json.loads((CATALOG / "synced_registries.json").read_text(encoding="utf-8"))
    biomes = {
        row["key"].encode("ascii") + b"\n"
        for row in synced["registries"]["minecraft:worldgen/biome"]
    }

    @lru_cache(maxsize=4096)
    def validate(tag, token):
        if tag == "biome":
            if not BIOME.fullmatch(token) or token not in biomes:
                raise ValueError(f"unknown or malformed biome {token!r}")
            return
        match = BLOCK.fullmatch(token)
        if not match:
            raise ValueError(f"malformed block state {token!r}")
        expected = blocks.get(match[1].decode("ascii"))
        if expected is None:
            raise ValueError(f"unknown block {token!r}")
        raw = match[2]
        pairs = [part.split("=", 1) for part in raw.decode("ascii").split(",")] if raw else []
        if len(pairs) != len(expected) or any(
            len(pair) != 2 or pair[0] != prop or pair[1] not in allowed
            for pair, (prop, allowed) in zip(pairs, expected)
        ):
            raise ValueError(f"noncanonical block state {token!r}")

    return validate


def verify(stream, validate):
    line = 0

    def read():
        nonlocal line
        line += 1
        value = stream.readline(MAX_LINE + 1)
        if len(value) > MAX_LINE:
            raise ValueError(f"line {line}: record exceeds {MAX_LINE} bytes")
        return value

    def require(expected):
        if read() != expected:
            raise ValueError(f"line {line}: expected {expected.rstrip()!r}")

    require(HEADER)
    for cz in range(-17, -14):
        for cx in range(-1, 2):
            require(f"chunk\t{cx}\t{cz}\n".encode())
            for tag, base, height in (("block", 16, 128), ("biome", 4, 32)):
                for y in range(height):
                    for z in range(base):
                        for x in range(base):
                            prefix = f"{tag}\t{cx * base + x}\t{y}\t{cz * base + z}\t".encode()
                            record = read()
                            if not record.startswith(prefix):
                                raise ValueError(f"line {line}: expected {prefix.rstrip()!r}")
                            try:
                                validate(tag, record[len(prefix):])
                            except ValueError as exc:
                                raise ValueError(f"line {line} ({prefix.rstrip()!r}): {exc}") from exc
    require(FOOTER)
    if stream.read(1):
        raise ValueError(f"line {line + 1}: unexpected data after footer")


def self_test(validate):
    from io import BytesIO

    validate("block", b"minecraft:basalt[axis=y]\n")
    validate("biome", b"minecraft:nether_wastes\n")
    cases = (
        ("block", b"minecraft:unknown[axis=y]\n"),
        ("block", b"minecraft:basalt[axis=w]\n"),
        ("block", b"minecraft:basalt[axis=y,axis=y]\n"),
        ("block", b"minecraft:basalt\n"),
        ("biome", b"minecraft:unknown\n"),
    )
    for tag, token in cases:
        try:
            validate(tag, token)
        except ValueError:
            continue
        raise RuntimeError(f"accepted invalid {tag}: {token!r}")
    for value, expected in ((b"wrong\n", "line 1"), (HEADER, "line 2"),
                            (b"x" * (MAX_LINE + 1), "record exceeds")):
        try:
            verify(BytesIO(value), validate)
        except ValueError as exc:
            if expected in str(exc):
                continue
            raise
        raise RuntimeError(f"accepted invalid stream ({expected})")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("raster", nargs="?", type=Path)
    source.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if not __debug__:
        parser.exit(2, "error: run without -O or -OO\n")
    try:
        validate = catalog_validator()
        if args.self_test:
            self_test(validate)
            print("PASS: Nether prefix validator self-test")
        else:
            with args.raster.open("rb") as stream:
                verify(stream, validate)
            print("PASS: canonical selected Nether prefix; 9 chunks, 294912 blocks, 4608 biome quarts")
    except (OSError, ValueError, KeyError, TypeError, RuntimeError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
