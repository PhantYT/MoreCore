"""Verify caller-pinned local Paper inputs; never fetch or run Java."""

import argparse
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import zipfile


MC_VERSION = "1.21.11"
MAX_MANIFEST = 64 * 1024
MAX_FILES = 256
MAX_MARKER_BYTES = 1024 * 1024
MAX_FILE = 256 * 1024 * 1024
MAX_TOTAL = 2 * 1024 * 1024 * 1024
SERVER_CLASSES = ("io/papermc/paperclip/Paperclip.class",)
API_CLASSES = (
    "org/bukkit/Bukkit.class",
    "org/bukkit/plugin/java/JavaPlugin.class",
    "io/papermc/paper/plugin/bootstrap/PluginBootstrap.class",
    "io/papermc/paper/plugin/loader/PluginLoader.class",
)


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate JSON key {key!r}")
        result[key] = value
    return result


def pins_from_manifest(raw):
    config = json.loads(raw, object_pairs_hook=unique_object)
    fields = {"schema", "minecraft", "paper_build", "server", "api", "cache"}
    if not isinstance(config, dict) or set(config) != fields:
        raise ValueError("unexpected manifest fields")
    if type(config["schema"]) is not int or config["schema"] != 1 or config["minecraft"] != MC_VERSION:
        raise ValueError("unsupported schema or Minecraft version")
    build = config["paper_build"]
    if type(build) is not int or not 1 <= build <= 1_000_000:
        raise ValueError("invalid Paper build number")
    cache = config["cache"]
    if not isinstance(cache, list) or not 1 <= len(cache) <= MAX_FILES:
        raise ValueError("a bounded nonempty cache inventory is required")
    pins = {}
    for role, pin in [("server", config["server"]), ("api", config["api"]), *(("cache", p) for p in cache)]:
        if not isinstance(pin, dict) or set(pin) != {"path", "sha256"}:
            raise ValueError(f"{role}: expected path and SHA-256")
        path, digest = pin["path"], pin["sha256"]
        if not isinstance(path, str) or not re.fullmatch(r"[a-zA-Z0-9._/-]{1,240}", path):
            raise ValueError(f"{role}: invalid relative POSIX path")
        parsed = PurePosixPath(path)
        if parsed.is_absolute() or not parsed.parts or ".." in parsed.parts or str(parsed) != path:
            raise ValueError(f"{role}: noncanonical relative path")
        if role == "cache":
            if len(parsed.parts) < 2 or parsed.parts[0] != "cache":
                raise ValueError("cache pin must be inside cache/")
        elif len(parsed.parts) != 1 or not path.endswith(".jar") or path == "cache":
            raise ValueError(f"{role}: expected a top-level .jar")
        if not isinstance(digest, str) or not re.fullmatch(r"[a-f0-9]{64}", digest):
            raise ValueError(f"{role}: expected a lowercase SHA-256")
        if path in pins:
            raise ValueError(f"{path}: duplicate artifact path")
        pins[path] = (role, digest)
    for path in pins:
        if any(str(parent) in pins for parent in PurePosixPath(path).parents):
            raise ValueError(f"{path}: artifact path is an ancestor of another pin")
    return build, pins


def stat_signature(metadata):
    return (metadata.st_dev, metadata.st_ino, metadata.st_size, metadata.st_mtime_ns, metadata.st_ctime_ns)


def verify_jar(stream, required):
    stream.seek(0)
    with zipfile.ZipFile(stream) as jar:
        names = jar.namelist()
        for name in required:
            if names.count(name) != 1:
                raise ValueError(f"missing or duplicate marker class {name}")
            info = jar.getinfo(name)
            if not 4 <= info.file_size <= MAX_MARKER_BYTES:
                raise ValueError(f"unbounded or truncated marker class {name}")
            with jar.open(info) as entry:
                # Read only role markers to EOF so ZIP CRC covers the full entry.
                marker = entry.read(MAX_MARKER_BYTES + 1)
                if len(marker) != info.file_size or marker[:4] != b"\xca\xfe\xba\xbe":
                    raise ValueError(f"invalid class-file marker in {name}")


def verify_file(parent, name, role, digest, used, total, api_snapshot=None):
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
    with os.fdopen(fd, "rb") as stream:
        metadata = os.fstat(stream.fileno())
        before = stat_signature(metadata)
        if not stat.S_ISREG(metadata.st_mode) or not 1 <= metadata.st_size <= MAX_FILE:
            raise ValueError(f"{name}: not an ordinary bounded nonempty artifact")
        identity = before[:2]
        if identity in used:
            raise ValueError(f"{name}: physical artifact was already used")
        used.add(identity)
        total += metadata.st_size
        if total > MAX_TOTAL:
            raise ValueError("artifacts exceed aggregate size budget")
        checksum = hashlib.sha256()
        unread = metadata.st_size
        while unread:
            block = stream.read(min(unread, 1024 * 1024))
            if not block:
                raise ValueError(f"{name}: shortened while reading")
            checksum.update(block)
            if role == "api" and api_snapshot is not None:
                api_snapshot.write(block)
            unread -= len(block)
        if stream.read(1) or checksum.hexdigest() != digest:
            raise ValueError(f"{name}: digest mismatch")
        if role != "cache":
            verify_jar(stream, SERVER_CLASSES if role == "server" else API_CLASSES)
        if before != stat_signature(os.fstat(stream.fileno())) or before != stat_signature(
            os.stat(name, dir_fd=parent, follow_symlinks=False)
        ):
            raise ValueError(f"{name}: changed during verification")
    return total


def verify_directory(root, pins, api_snapshot=None):
    used = set()
    total = 0
    for path, (role, digest) in pins.items():
        if role != "cache":
            total = verify_file(root, path, role, digest, used, total, api_snapshot)

    # Traverse only explicitly pinned cache subtrees; unpinned files and
    # directories fail without opening or reading their contents.
    expected = {}
    for path, (role, _) in pins.items():
        if role != "cache":
            continue
        parts = path.split("/")
        for i in range(1, len(parts)):
            expected.setdefault("/".join(parts[:i]), set()).add(parts[i])

    def cache_at(parent, leaf, rel, total):
        fd = os.open(leaf, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
        try:
            before = stat_signature(os.fstat(fd))
            # scandir consumes directory entries lazily. Refuse an extra
            # entry immediately rather than materializing an arbitrary tree.
            seen = set()
            with os.scandir(fd) as entries:
                for entry in entries:
                    name = entry.name
                    if name not in expected[rel]:
                        raise ValueError(f"{rel}: unpinned cache entry {name!r}")
                    seen.add(name)
                    path = f"{rel}/{name}"
                    if path in pins:
                        role, digest = pins[path]
                        total = verify_file(fd, name, role, digest, used, total)
                    else:
                        total = cache_at(fd, name, path, total)
            if seen != expected[rel]:
                raise ValueError(f"{rel}: missing pinned cache entries")
            if before != stat_signature(os.fstat(fd)) or before != stat_signature(
                os.stat(leaf, dir_fd=parent, follow_symlinks=False)
            ):
                raise ValueError(f"{rel}: cache directory changed during verification")
            return total
        finally:
            os.close(fd)

    cache_at(root, "cache", "cache", total)


def verify(root_path, manifest_path, *, api_snapshot=None):
    if not all(hasattr(os, flag) for flag in ("O_DIRECTORY", "O_NOFOLLOW", "O_NONBLOCK")):
        raise ValueError("this offline verifier requires POSIX no-follow directory handles")
    # Open an independently supplied manifest, never discover pins through
    # metadata inside an untrusted artifact or the cache being verified.
    fd = os.open(manifest_path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, "rb") as manifest:
        metadata = os.fstat(manifest.fileno())
        if not stat.S_ISREG(metadata.st_mode):
            raise ValueError("manifest is not an ordinary file")
        if metadata.st_size > MAX_MANIFEST:
            raise ValueError("manifest too large")
        raw = manifest.read(MAX_MANIFEST + 1)
        if len(raw) != metadata.st_size:
            raise ValueError("pin manifest changed while reading")
        build, pins = pins_from_manifest(raw)
        root = os.open(root_path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
        try:
            before = stat_signature(os.fstat(root))
            verify_directory(root, pins, api_snapshot)
            if before != stat_signature(os.fstat(root)) or before != stat_signature(
                os.stat(root_path, follow_symlinks=False)
            ):
                raise ValueError("artifact root changed during verification")
            # Evidence is for this exact manifest, not an identically named
            # replacement. This is a final observation, not a writer lock.
            pinned = stat_signature(metadata)
            if pinned != stat_signature(os.fstat(manifest.fileno())) or pinned != stat_signature(
                os.stat(manifest_path, follow_symlinks=False)
            ):
                raise ValueError("pin manifest changed during verification")
        finally:
            os.close(root)
    return build, len(pins)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("artifact_root", type=Path)
    parser.add_argument("pin_manifest", type=Path)
    args = parser.parse_args()
    try:
        build, count = verify(args.artifact_root, args.pin_manifest)
    except (OSError, ValueError, UnicodeError, zipfile.BadZipFile, RuntimeError) as error:
        parser.exit(1, f"Paper artifact verification refused: {error}\n")
    print(f"Paper {MC_VERSION} build {build}: {count} local pinned inputs matched.")
    print("No downloads or lifecycle execution; cache sufficiency and official provenance not attested.")


if __name__ == "__main__":
    main()
