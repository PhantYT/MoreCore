"""Stage pinned Vault 1.7.3-b131 config and verify egress denial. Never runs Vault."""
import errno
import hashlib
import io
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import zipfile

VAULT_SHA = "a6b5ed97f43a5cf5bbaf00a7c8cd23c5afc9bd003f849875af8b36e6cf77d01d"
DESCRIPTOR_SHA = "70a96576107c1149b4bddb8f386f9a33126ddede9a38a65ac06ec1fc5e16c9ea"


def require_isolated(outer):
    namespace = os.readlink("/proc/self/ns/net")
    if namespace == outer or [line.split(":", 1)[0].strip() for line in Path("/proc/net/dev").read_text().splitlines()[2:]] != ["lo"]:
        raise RuntimeError("Not a new loopback-only network namespace")
    if any(line.strip() and not line.startswith("Iface") for line in Path("/proc/net/route").read_text().splitlines()):
        raise RuntimeError("IPv4 route exists")
    for route in Path("/proc/net/ipv6_route").read_text().splitlines():
        # Kernel IPv6 unreachable routes are represented using the loopback interface.
        if route.split()[-1] != "lo":
            raise RuntimeError("IPv6 route exists")
    for family, address in [(socket.AF_INET, ("192.0.2.1", 443)),
                            (socket.AF_INET6, ("2001:db8::1", 443, 0, 0))]:
        try:
            with socket.socket(family, socket.SOCK_STREAM) as probe:
                probe.settimeout(1)
                result = probe.connect_ex(address)
        except OSError as exc:
            result = exc.errno
        if result not in {errno.ENETUNREACH, errno.EHOSTUNREACH, errno.EAFNOSUPPORT, errno.EPROTONOSUPPORT} and not (family == socket.AF_INET6 and result == errno.EADDRNOTAVAIL):
            raise RuntimeError(f"No independent network-denial proof: errno={result}")
    print(f"PASS: fresh {namespace}, only loopback, IPv4/IPv6 unreachable", flush=True)


def stage(path, scratch):
    with path.open("rb") as jar:
        raw = jar.read(272260)
    if len(raw) != 272259 or hashlib.sha256(raw).hexdigest() != VAULT_SHA:
        raise SystemExit("Vault official release SHA256 mismatch")
    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        if hashlib.sha256(archive.read("plugin.yml")).hexdigest() != DESCRIPTOR_SHA:
            raise SystemExit("Vault descriptor SHA256 mismatch")
        if not {"net/milkbowl/vault/Vault.class", "net/milkbowl/vault/Vault$1$1.class",
                "net/milkbowl/vault/metrics/bukkit/Metrics.class"} <= set(archive.namelist()):
            raise SystemExit("Expected release classfile inventory incomplete")
    plugins = scratch / "plugins"
    (plugins / "Vault").mkdir(parents=True)
    (plugins / "bStats").mkdir()
    (plugins / "Vault.jar").write_bytes(raw)
    (plugins / "Vault" / "config.yml").write_text("update-check: false\n", encoding="utf-8")
    (plugins / "bStats" / "config.yml").write_text(
        "enabled: false\nserverUuid: '00000000-0000-4000-8000-000000000001'\n"
        "logFailedRequests: false\nlogSentData: false\nlogResponseStatusText: false\n", encoding="utf-8")


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "--namespace-check":
        require_isolated(sys.argv[2])
        return
    if len(sys.argv) != 2:
        raise SystemExit("usage: test-vault-disabled-profile.py /path/to/official/Vault.jar")
    source = Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="morecore-vault-disabled-") as temp:
        scratch = Path(temp)
        stage(source, scratch)
        subprocess.run(["/usr/bin/unshare", "-Urn", sys.executable, "-I", str(Path(__file__).resolve()),
                        "--namespace-check", os.readlink("/proc/self/ns/net")],
                       stdin=subprocess.DEVNULL, env={"PATH": "/usr/bin:/bin", "HOME": temp, "TMPDIR": temp},
                       cwd=scratch, close_fds=True, timeout=10, check=True)
    print("PASS: official Vault archive verified and both telemetry configs staged; no Vault execution")


if __name__ == "__main__":
    main()
