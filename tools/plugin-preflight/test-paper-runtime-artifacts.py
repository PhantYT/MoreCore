"""Owned synthetic tests for the static verifier, not a Paper lifecycle test."""

import hashlib
import importlib.util
import json
import os
import shutil
import subprocess
import sys
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zipfile


HERE = Path(__file__).parent
SPEC = importlib.util.spec_from_file_location("paper_runtime_artifacts", HERE / "check-paper-runtime-artifacts.py")
CHECK = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(CHECK)


@unittest.skipUnless(os.name == "posix", "requires no-follow POSIX handles")
class ArtifactPins(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        home = Path(self.temp.name)
        self.root = home / "inputs"
        self.root.mkdir()
        (self.root / "cache" / "nested").mkdir(parents=True)
        self.server = self.root / "paper.jar"
        self.api = self.root / "paper-api.jar"
        self.cached = self.root / "cache" / "nested" / "prepared.bin"
        self.write_jar(self.server, CHECK.SERVER_CLASSES)
        self.write_jar(self.api, CHECK.API_CLASSES)
        self.cached.write_bytes(b"synthetic local cache")
        self.manifest = home / "pins.json"
        self.pins = {
            "schema": 1, "minecraft": "1.21.11", "paper_build": 9,
            "server": self.pin(self.server), "api": self.pin(self.api), "cache": [self.pin(self.cached)],
        }

    def write_jar(self, path, markers):
        with zipfile.ZipFile(path, "w") as jar:
            for marker in markers:
                jar.writestr(marker, bytes.fromhex("cafebabe"))
            jar.writestr("not-for-execution", "synthetic fixture only")

    def pin(self, path):
        return {"path": path.relative_to(self.root).as_posix(), "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}

    def verify(self):
        self.manifest.write_text(json.dumps(self.pins), encoding="utf-8")
        return CHECK.verify(self.root, self.manifest)

    def test_exact_pins_match_read_only(self):
        paths = (self.server, self.api, self.cached)
        before = [path.read_bytes() for path in paths]
        self.assertEqual(self.verify(), (9, 3))
        self.assertEqual([path.read_bytes() for path in paths], before)

    def test_replaced_artifact_root_refused_even_with_identical_files(self):
        verify_directory = CHECK.verify_directory

        def verify_then_replace(root, pins, api_snapshot):
            verify_directory(root, pins, api_snapshot)
            detached = self.root.with_name("detached")
            self.root.rename(detached)
            shutil.copytree(detached, self.root)

        with patch.object(CHECK, "verify_directory", side_effect=verify_then_replace):
            with self.assertRaisesRegex(ValueError, "artifact root changed"):
                self.verify()
        self.assertEqual(self.verify(), (9, 3))

    def test_pin_manifest_identical_replacement_refused(self):
        verify_directory = CHECK.verify_directory
        detached = self.manifest.with_name("detached-pins.json")
        raw = json.dumps(self.pins).encode("utf-8")
        self.manifest.write_bytes(raw)

        def verify_then_replace(root, pins, api_snapshot):
            verify_directory(root, pins, api_snapshot)
            self.manifest.rename(detached)
            self.manifest.write_bytes(raw)

        with patch.object(CHECK, "verify_directory", side_effect=verify_then_replace):
            with self.assertRaisesRegex(ValueError, "pin manifest changed during verification"):
                CHECK.verify(self.root, self.manifest)
        self.assertEqual(self.manifest.read_bytes(), detached.read_bytes())
        self.assertEqual(CHECK.verify(self.root, self.manifest), (9, 3))

    def test_rehearsal_never_launches_even_when_pins_match(self):
        command = [sys.executable, "-B", str(HERE / "check-paper-native-rehearsal.py"),
                   str(self.root), str(self.manifest)]
        missing = subprocess.run(command, capture_output=True, text=True, timeout=10)
        self.assertEqual(missing.returncode, 1)
        self.assertIn("blocked before launch", missing.stderr)
        self.assertEqual(self.verify(), (9, 3))
        matched = subprocess.run(command, capture_output=True, text=True, timeout=10)
        self.assertEqual(matched.returncode, 2)
        self.assertIn("3 local pins matched", matched.stderr)
        self.assertIn("compilation and native launch were not run", matched.stderr)

    def test_missing_and_unpinned_cache_entries(self):
        self.cached.unlink()
        with self.assertRaisesRegex(ValueError, "missing pinned"):
            self.verify()
        extra = self.cached.with_name("untrusted.bin")
        extra.write_bytes(b"dont inspect me")
        with self.assertRaisesRegex(ValueError, "unpinned cache entry"):
            self.verify()

    def test_exact_hash_is_required_even_for_structurally_valid_zip(self):
        self.cached.write_bytes(b"mutation")
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            self.verify()
        self.cached.write_bytes(b"synthetic local cache")
        with zipfile.ZipFile(self.server, "a") as jar:
            jar.writestr("extra", "modified")
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            self.verify()

    def test_repinned_corrupt_marker_tail_and_oversize_refused(self):
        marker = CHECK.SERVER_CLASSES[0]
        payload = bytes.fromhex("cafebabe") + b"m" * 8192
        with zipfile.ZipFile(self.server, "w", compression=zipfile.ZIP_STORED) as jar:
            jar.writestr(marker, payload)
        archive = self.server.read_bytes()
        tail = archive.index(payload) + len(payload) - 1
        self.server.write_bytes(archive[:tail] + b"x" + archive[tail + 1:])
        self.pins["server"] = self.pin(self.server)
        with self.assertRaisesRegex(zipfile.BadZipFile, "Bad CRC-32"):
            self.verify()
        with zipfile.ZipFile(self.server, "w", compression=zipfile.ZIP_DEFLATED) as jar:
            jar.writestr(marker, payload[:4] + b"m" * CHECK.MAX_MARKER_BYTES)
        self.pins["server"] = self.pin(self.server)
        with self.assertRaisesRegex(ValueError, "unbounded or truncated marker class"):
            self.verify()

    def test_api_missing_java_plugin_superclass_refused_even_when_pinned(self):
        superclass = "org/bukkit/plugin/java/JavaPlugin.class"
        self.write_jar(self.api, [name for name in CHECK.API_CLASSES if name != superclass])
        self.pins["api"] = self.pin(self.api)
        paths = (self.server, self.api, self.cached)
        before = [path.read_bytes() for path in paths]
        with self.assertRaisesRegex(ValueError, "missing or duplicate marker class .*JavaPlugin"):
            self.verify()
        self.assertEqual([path.read_bytes() for path in paths], before)

    def test_roles_cannot_be_substituted_even_with_updated_pin(self):
        self.server.write_bytes(self.api.read_bytes())
        self.pins["server"] = self.pin(self.server)
        with self.assertRaisesRegex(ValueError, "marker class"):
            self.verify()

    def test_symlink_and_physical_artifact_reuse_refused(self):
        other = self.cached.with_name("alias.bin")
        other.symlink_to(self.cached.name)
        self.pins["cache"].append(dict(self.pins["cache"][0], path="cache/nested/alias.bin"))
        with self.assertRaises(OSError):
            self.verify()
        other.unlink()
        os.link(self.cached, other)
        with self.assertRaisesRegex(ValueError, "physical artifact"):
            self.verify()

    def test_linked_cache_directory_refused(self):
        nested = self.cached.parent
        target = self.root.with_name("other")
        nested.rename(target)
        nested.symlink_to(target, target_is_directory=True)
        with self.assertRaises(OSError):
            self.verify()

    def test_manifest_paths_types_and_duplicate_keys(self):
        for bad in ("/cache/test", "cache/../test", "cache//test", "cache/test/.", "test"):
            self.pins["cache"][0]["path"] = bad
            with self.subTest(path=bad), self.assertRaises(ValueError):
                self.verify()
        self.pins["cache"] = [self.pin(self.cached)]
        self.pins["cache"].append(dict(self.pins["cache"][0], path="cache/nested"))
        with self.assertRaisesRegex(ValueError, "ancestor"):
            self.verify()
        del self.pins["cache"][-1]
        self.pins["paper_build"] = True
        with self.assertRaisesRegex(ValueError, "invalid Paper build"):
            self.verify()
        self.manifest.write_text('{"schema": 1, "schema": 1}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "duplicate JSON key"):
            CHECK.verify(self.root, self.manifest)

    def test_fifo_artifact_refused_without_blocking(self):
        self.cached.unlink()
        os.mkfifo(self.cached)
        with self.assertRaisesRegex(ValueError, "ordinary bounded"):
            self.verify()


if __name__ == "__main__":
    unittest.main()
