#!/usr/bin/env python3
"""Read one inline Zlib chunk from the matching Anvil file and emit raw NBT to stdout."""

import argparse
import sys
import zlib
from pathlib import Path

SECTOR = 4096
MAX_NBT = 16 * 1024 * 1024


def extract(path: Path, cx: int, cz: int) -> bytes:
    if path.name != f"r.{cx // 32}.{cz // 32}.mca":
        raise ValueError("the file name does not match the requested chunk's region")
    index = cx % 32 + 32 * (cz % 32)
    with path.open("rb") as region:
        region.seek(index * 4)
        location = region.read(4)
        if len(location) != 4:
            raise ValueError("truncated location table")
        sector, count = int.from_bytes(location[:3], "big"), location[3]
        if sector < 2 or not count:
            raise ValueError("missing or invalid chunk slot")
        region.seek(sector * SECTOR)
        header = region.read(5)
        if len(header) != 5:
            raise ValueError("truncated chunk header")
        length = int.from_bytes(header[:4], "big")
        if not 1 < length <= count * SECTOR - 4:
            raise ValueError("record length exceeds its reserved Anvil sectors")
        if header[4] != 2:
            raise ValueError("only inline Zlib records are supported by this fixture extractor")
        compressed = region.read(length - 1)
        if len(compressed) != length - 1:
            raise ValueError("truncated chunk payload")
    inflater = zlib.decompressobj()
    raw = inflater.decompress(compressed, MAX_NBT + 1)
    if len(raw) > MAX_NBT or not inflater.eof or inflater.unused_data or inflater.unconsumed_tail:
        raise ValueError("invalid or oversized Zlib chunk")
    return raw


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("region", type=Path)
    parser.add_argument("chunk_x", type=int)
    parser.add_argument("chunk_z", type=int)
    args = parser.parse_args()
    try:
        raw = extract(args.region, args.chunk_x, args.chunk_z)
    except (OSError, ValueError, zlib.error) as error:
        parser.exit(1, f"extract_anvil_zlib: {error}\n")
    sys.stdout.buffer.write(raw)


if __name__ == "__main__":
    main()
