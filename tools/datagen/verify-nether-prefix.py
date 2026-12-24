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


def verify(stream, validate, observe=None, require_eof=True):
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
                                token = record[len(prefix):]
                                validate(tag, token)
                                if observe is not None:
                                    observe(tag, (cx * base + x, y, cz * base + z), token)
                            except ValueError as exc:
                                raise ValueError(f"line {line} ({prefix.rstrip()!r}): {exc}") from exc
    require(FOOTER)
    if require_eof and stream.read(1):
        raise ValueError(f"line {line + 1}: unexpected data after footer")


COMPARISON = b"morecore-nether-debris-comparison-v1\n"
ELIGIBLE = {b"minecraft:netherrack\n", b"minecraft:basalt[axis=x]\n",
            b"minecraft:basalt[axis=y]\n", b"minecraft:basalt[axis=z]\n",
            b"minecraft:blackstone\n"}
DEBRIS = b"minecraft:ancient_debris\n"


def require_record(stream, expected):
    if stream.readline(MAX_LINE + 1) != expected:
        raise ValueError(f"comparison: expected {expected.rstrip()!r}")


def coordinates(stream, prefix, count):
    line = stream.readline(MAX_LINE + 1)
    if len(line) > MAX_LINE or not line.endswith(b"\n") or not line.startswith(prefix):
        raise ValueError(f"comparison: expected {prefix.rstrip()!r} coordinates")
    values = line[len(prefix):-1].split(b"\t")
    if len(values) != count or any(not re.fullmatch(rb"-?(?:0|[1-9][0-9]{0,8})", v) for v in values):
        raise ValueError("comparison: invalid integer fields")
    numbers = tuple(map(int, values))
    if any(str(n).encode("ascii") != v for n, v in zip(numbers, values)):
        raise ValueError("comparison: noncanonical integer fields")
    return numbers


def verify_writes(stream, changes):
    seen = set()
    for variant, limit, max_y in ((b"large", 3, 24), (b"small", 2, 119)):
        x, y, z, count = coordinates(stream, b"run\t" + variant + b"\t", 4)
        if not (0 <= x < 16 and 8 <= y <= max_y and -256 <= z < -240 and 0 <= count <= limit):
            raise ValueError("comparison: out-of-range run")
        for index in range(count):
            at = coordinates(stream, f"write\t{index}\t".encode(), 3)
            if not (-16 <= at[0] < 32 and 0 <= at[1] < 128 and -272 <= at[2] < -224):
                raise ValueError("comparison: write outside nine chunks")
            if any(abs(a - b) >= limit for a, b in zip(at, (x, y, z))):
                raise ValueError("comparison: write outside scatter radius")
            if at in seen or at not in changes:
                raise ValueError("comparison: duplicate or unaccounted write")
            seen.add(at)
    require_record(stream, b"end-comparison\n")
    if stream.read(1) or seen != changes:
        raise ValueError("comparison: extra data or missing writes")


def verify_comparison(stream, validate):
    """Check all paired canonical keys and exact write membership.

    Sequence indices preserve producer order for a future independent oracle;
    this contract alone cannot prove native RNG order or feature parity.
    """
    require_record(stream, COMPARISON)
    require_record(stream, b"before\n")
    before = []
    verify(stream, validate, lambda tag, at, token: before.append(token), require_eof=False)
    require_record(stream, b"after\n")
    tokens = iter(before)
    changes = set()

    def compare(tag, at, token):
        old = next(tokens)
        if old != token:
            if tag != "block" or old not in ELIGIBLE or token != DEBRIS:
                raise ValueError(f"comparison: invalid transition at {at}")
            changes.add(at)

    verify(stream, validate, compare, require_eof=False)
    verify_writes(stream, changes)


def match_comparisons(candidate, reference, validate):
    """Match two exports record for record while validating their shared contract."""
    class ExactPair:
        line = 0

        def match(self, actual, expected):
            self.line += 1
            if actual != expected:
                raise ValueError(
                    f"comparison match: record {self.line} differs: "
                    f"candidate {actual[:120]!r}, reference {expected[:120]!r}"
                )
            return actual

        def readline(self, size):
            return self.match(candidate.readline(size), reference.readline(size))

        def read(self, size):
            return self.match(candidate.read(size), reference.read(size))

    verify_comparison(ExactPair(), validate)


def comparison_self_test(validate):
    from io import BytesIO

    # Synthetic all-nine fixture including a boundary write and unchanged biomes.
    def raster(changes):
        rows = [HEADER]
        for cz in range(-17, -14):
            for cx in range(-1, 2):
                rows.append(f"chunk\t{cx}\t{cz}\n".encode())
                for tag, base, height in (("block", 16, 128), ("biome", 4, 32)):
                    for y in range(height):
                        for z in range(base):
                            for x in range(base):
                                at = (cx * base + x, y, cz * base + z)
                                token = ((DEBRIS if at in changes else b"minecraft:netherrack\n")
                                         if tag == "block" else b"minecraft:nether_wastes\n")
                                rows.append(f"{tag}\t{at[0]}\t{y}\t{at[2]}\t".encode() + token)
        rows.append(FOOTER)
        return b"".join(rows)

    changed = {(-1, 8, -256), (0, 8, -256), (0, 9, -256)}
    writes = (b"run\tlarge\t0\t8\t-256\t2\nwrite\t0\t-1\t8\t-256\nwrite\t1\t0\t8\t-256\n"
              b"run\tsmall\t0\t9\t-256\t1\nwrite\t0\t0\t9\t-256\n"
              b"end-comparison\n")
    before, after = raster(set()), raster(changed)
    bundle = COMPARISON + b"before\n" + before + b"after\n" + after + writes
    verify_comparison(BytesIO(bundle), validate)
    match_comparisons(BytesIO(bundle), BytesIO(bundle), validate)
    # Both replays are independently valid, but order is part of the match.
    reordered = bundle.replace(
        b"write\t0\t-1\t8\t-256\nwrite\t1\t0\t8\t-256\n",
        b"write\t0\t0\t8\t-256\nwrite\t1\t-1\t8\t-256\n",
        1,
    )
    verify_comparison(BytesIO(reordered), validate)
    try:
        match_comparisons(BytesIO(bundle), BytesIO(reordered), validate)
    except ValueError as exc:
        if "comparison match: record" not in str(exc):
            raise
    else:
        raise RuntimeError("comparison match accepted different write order")

    def rejected(check, data):
        try:
            check(BytesIO(data))
        except ValueError:
            return
        raise RuntimeError("comparison accepted malformed fixture")

    rejected(lambda stream: match_comparisons(stream, BytesIO(COMPARISON), validate), COMPARISON)

    for bad in (
        writes.replace(b"run\tlarge", b"run\tsmall", 1),
        writes.replace(b"write\t0", b"write\t1", 1),
        writes.replace(b"0\t9\t-256\nend", b"-1\t8\t-256\nend"),
        writes.replace(b"-1\t8\t-256", b"-17\t8\t-256", 1),
        writes.replace(b"2\nwrite\t0\t-1\t8\t-256\nwrite\t1\t0\t8\t-256\n",
                       b"1\nwrite\t0\t-1\t8\t-256\n", 1),
        writes + b"extra\n",
    ):
        rejected(lambda stream: verify_writes(stream, changed), bad)
    for bad_after in (
        after.replace(b"block\t-1\t8\t-256\tminecraft:ancient_debris",
                      b"block\t-1\t8\t-256\tminecraft:air", 1),
        after.replace(b"biome\t-4\t0\t-68\tminecraft:nether_wastes",
                      b"biome\t-4\t0\t-68\tminecraft:warped_forest", 1),
        after.replace(b"block\t-16\t0\t-272", b"block\t-15\t0\t-272", 1),
    ):
        rejected(lambda stream: verify_comparison(stream, validate),
                 COMPARISON + b"before\n" + before + b"after\n" + bad_after + writes)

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
    source.add_argument("--comparison", type=Path)
    source.add_argument("--match-comparison", nargs=2, type=Path, metavar=("CANDIDATE", "REFERENCE"))
    source.add_argument("--comparison-self-test", action="store_true")
    args = parser.parse_args()
    if not __debug__:
        parser.exit(2, "error: run without -O or -OO\n")
    try:
        validate = catalog_validator()
        if args.self_test:
            self_test(validate)
            print("PASS: Nether prefix validator self-test")
        elif args.comparison_self_test:
            comparison_self_test(validate)
            print("PASS: Nether debris comparison contract self-test")
        elif args.match_comparison:
            candidate, reference = args.match_comparison
            with candidate.open("rb") as left, reference.open("rb") as right:
                match_comparisons(left, right, validate)
            print("PASS: exact Nether debris comparison match (input provenance not verified)")
        elif args.comparison:
            with args.comparison.open("rb") as stream:
                verify_comparison(stream, validate)
            print("PASS: paired Nether debris rasters and ordered-write contract (not native parity)")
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
