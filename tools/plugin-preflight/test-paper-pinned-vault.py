"""One-shot unmodified Vault 1.7.3-b131 probe. Linux user/mount/net namespace required."""
import os
from pathlib import Path
import runpy
import stat
import subprocess
import sys
import tempfile

BASE = Path(__file__).resolve().parent
PROFILE = runpy.run_path(str(BASE / "test-vault-disabled-profile.py"))
PINS = runpy.run_path(str(BASE / "test-paper-owned-bootstrap.py"))
JRE = "/usr/lib/jvm/java-21-openjdk-amd64"
ENV = {"PATH": "/usr/bin:/bin", "HOME": "/tmp", "LANG": "C",
       "LD_LIBRARY_PATH": f"{JRE}/lib:{JRE}/lib/server"}


def isolated(root, outer):
    PROFILE["require_isolated"](outer)
    if any(stat.S_ISSOCK(os.fstat(fd).st_mode) for fd in (0, 1, 2)):
        raise SystemExit("Inherited socket on stdio")
    for fd in (int(name) for name in os.listdir("/proc/self/fd") if int(name) > 2):
        try:
            os.fstat(fd)
        except OSError:
            continue
        raise SystemExit(f"Inherited descriptor: {fd}")

    def mount(*args):
        subprocess.run(["/usr/bin/mount", *args], env=ENV, check=True, timeout=5)

    mount("--make-rprivate", "/")
    for source in ("/usr/lib", "/usr/lib64", "/usr/bin/setpriv", "/etc/java-21-openjdk"):
        target = root / source.lstrip("/")
        if Path(source).is_file():
            target.parent.mkdir(parents=True, exist_ok=True)
            target.touch()
        else:
            target.mkdir(parents=True, exist_ok=True)
        mount("--bind", source, str(target))
        mount("-o", "remount,bind,ro,nosuid,nodev", str(target))
    for dev in ("null", "random", "urandom"):
        target = root / "dev" / dev
        target.touch()
        mount("--bind", f"/dev/{dev}", str(target))
    paths = ["/probe/host", "/probe/paper.jar", *[f"/probe/{name}" for name in PINS["DEPENDENCIES"]]]
    os.chroot(root)
    os.chdir("/probe")
    os.execve("/usr/bin/setpriv", ["setpriv", "--bounding-set=-all", "--inh-caps=-all", "--ambient-caps=-all",
               "--no-new-privs", f"{JRE}/bin/java", "-XX:-UsePerfData", "-Djava.io.tmpdir=/tmp",
               "-Duser.home=/tmp", "-cp", ":".join(paths), "PaperPinnedVaultProbe"], ENV)


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "--isolated":
        isolated(Path(sys.argv[2]), sys.argv[3])
        return
    if len(sys.argv) != 4:
        raise SystemExit("usage: test-paper-pinned-vault.py Vault.jar Paper-api.jar pinned-lib-dir")
    vault, api, library = [Path(arg).resolve(strict=True) for arg in sys.argv[1:]]
    with tempfile.TemporaryDirectory(prefix="morecore-vault-root-", dir="/dev/shm") as temp:
        root = Path(temp)
        for directory in ("dev", "tmp", "probe"):
            (root / directory).mkdir()
        for directory in ("lib", "lib64"):
            (root / directory).symlink_to(f"usr/{directory}")
        probe = root / "probe"
        PROFILE["stage"](vault, probe)
        copy = PINS["copy_pinned"]
        paper = copy(api, probe / "paper.jar", PINS["PAPER_SHA256"])
        libs = [copy(library / name, probe / name, pin) for name, pin in PINS["DEPENDENCIES"].items()]
        out = probe / "host"
        sources = ["PaperLifecycleCapability", "BukkitServicesHost", "BukkitCommandsHost",
                   "PaperOwnedTickScheduler", "PaperOwnedPluginManager", "PaperPinnedVaultLoader", "PaperPinnedVaultProbe"]
        cp = os.pathsep.join(map(str, [paper, *libs]))
        subprocess.run([f"{JRE}/bin/java", "-XX:-UsePerfData", "-m", "jdk.compiler/com.sun.tools.javac.Main", "-proc:none",
                        "-cp", cp, "-d", str(out), *[str(BASE / f"{source}.java") for source in sources]],
                       env={"PATH": "/usr/bin:/bin", "LANG": "C", "HOME": temp}, cwd=probe,
                       stdin=subprocess.DEVNULL, close_fds=True, timeout=30, check=True)
        svc = out / "META-INF" / "services"
        svc.mkdir(parents=True)
        for iface, provider in (("org.bukkit.plugin.PluginLoader", "InertPluginLoader"),
                                ("io.papermc.paper.ServerBuildInfo", "BuildInfo")):
            (svc / iface).write_text(f"PaperPinnedVaultProbe${provider}\n", encoding="utf-8")
        result = subprocess.run(["/usr/bin/unshare", "-Urnm", "/usr/bin/python3", "-I", str(Path(__file__).resolve()),
                                 "--isolated", temp, os.readlink("/proc/self/ns/net")],
                                env=ENV, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                close_fds=True, timeout=30)
        print(result.stdout.decode("utf-8", errors="replace"), end="")
        result.check_returncode()


if __name__ == "__main__":
    main()
