"""One-shot Paper 1.21.11 owned fixture in a fresh JVM; downloads nothing.

Supply JDK home, the pinned Paper API JAR, and the directory of pinned libraries.
Library versions come from the official Paper POM and referenced POMs at Maven Central;
Brigadier is from libraries.minecraft.net, and bungee-chat.jar is the Paper repository's
net.md-5:bungeecord-chat:1.21-R0.2-deprecated+build.21.
"""
import argparse
import hashlib
import os
from pathlib import Path
import runpy
import stat
import subprocess
import sys
import tempfile

PAPER_SHA256 = "c577b181c11a8674310e56c92a91e31c010b7f04c9bd10b91c3be18374401070"
DEPENDENCIES = {
    "adventure-api-4.26.1.jar": "551e536b9ea868f30e72c7900a309b35124ee7d4889fa3b3aed0910299751a26",
    "adventure-key-4.26.1.jar": "eec172d63db77b40eb7abeeb25f65eedea89bd30264d057b68b12fecb731be5e",
    "adventure-text-minimessage-4.26.1.jar": "1d43451e9af473252dc8af3e8084238d5ce68ad43af0e3b7383eb3d4b63fff9f",
    "adventure-text-serializer-gson-4.26.1.jar": "e4a908dedc4acb4305083d916d362ddc2b21ecf452d577a0be665280bddae9fc",
    "adventure-text-serializer-json-4.26.1.jar": "55c64b4333d5d2968a0125b8f29dae7cfba15392d5f99f78dbaea711cb0d4dc2",
    "adventure-text-serializer-legacy-4.26.1.jar": "721107bc213572454df1bfbe438dba630e30457550c750b7a154b35dc3264aa8",
    "adventure-text-serializer-plain-4.26.1.jar": "39b9bfe5790f645605ff5464382c0e062476f48f9bfb2548801f275f12faf405",
    "brigadier-1.3.10.jar": "c8ee4136e474ac7723ca2b432ec8d1a2bc88ef7d1ec57c314ba9e33cdc83dd75",
    "bungee-chat.jar": "ce930b3ee048520a0ab538eb8d1627b301367fc1b300837235387aded6d89ba1",
    "examination-api-1.3.0.jar": "c9237ffecb05428f6eff86216246ac70ce0b47b04c08ea7ca35020fde57f8492",
    "examination-string-1.3.0.jar": "7d01fc25a4bb3af0e1662685455f4541fbf4626216ea5846e455c1491e156b8c",
    "fastutil-8.5.15.jar": "cffeb6673bdf1e6e4377d684df2f55ac359cf5cf6df613e05e62deeea500936a",
    "gson-2.11.0.jar": "57928d6e5a6edeb2abd3770a8f95ba44dce45f3b23b7a9dc2b309c581552a78b",
    "guava-33.3.1-jre.jar": "4bf0e2c5af8e4525c96e8fde17a4f7307f97f8478f11c4c8e35a0e3298ae4e90",
    "joml-1.10.8.jar": "bf19510145178df82cd3bd37edd514c13f411531ec5545299fd3abcbc98fe7c2",
    "option-1.1.0.jar": "97b69b4b17dfe02217c9131ad342564cbc9aebd04c75eb689639b5f78fd4b11c",
    "slf4j-api-2.0.16.jar": "a12578dde1ba00bd9b816d388a0b879928d00bab3c83c240f7013bf4196c579a",
    "snakeyaml-2.2.jar": "1467931448a0817696ae2805b7b8b20bfb082652bf9c4efaed528930dc49389b",
}
WITNESS = """
package morecore.paperfixture;
public final class BootstrapWitness extends org.bukkit.plugin.java.JavaPlugin implements org.bukkit.event.Listener, Runnable {
    private int stage;
    private int taskRuns;
    private int enableEvents;
    private int startupEvents;
    public int startupEvents() { return startupEvents; }
    public void started(org.bukkit.event.server.ServerLoadEvent event) {
        if (event.getType() != org.bukkit.event.server.ServerLoadEvent.LoadType.STARTUP ||
                !isEnabled() || stage != 2 || startupEvents++ != 0)
            throw new AssertionError("expected a single active STARTUP callback");
    }
    private int echoCalls;
    public int echoCalls() { return echoCalls; }
    public int enableEvents() { return enableEvents; }
    @org.bukkit.event.EventHandler(priority = org.bukkit.event.EventPriority.MONITOR)
    public void enabled(org.bukkit.event.server.PluginEnableEvent event) {
        if (event.getPlugin() != this) throw new AssertionError("event identity");
        enableEvents++;
    }
    @org.bukkit.event.EventHandler(priority = org.bukkit.event.EventPriority.MONITOR)
    public void joined(org.bukkit.event.player.PlayerJoinEvent event) {
        throw new AssertionError("unexpected synthetic player event");
    }
    private org.bukkit.scheduler.BukkitTask teardownTask;
    @Override public void run() { throw new AssertionError("disabled updater executed"); }
    public int taskRuns() { return taskRuns; }
    public int stage() { return stage; }
    @Override public void onLoad() {
        if (stage++ != 0 || isEnabled()) throw new AssertionError("load order");
    }
    @Override public void onEnable() {
        if (stage++ != 1 || !isEnabled()) throw new AssertionError("enable order");
        var scheduler = getServer().getScheduler();
        var manager = getServer().getPluginManager();
        manager.registerEvents(this, this);
        try {
            manager.registerEvents(this, this);
            throw new AssertionError("duplicate listener admitted");
        } catch (IllegalArgumentException expected) { }
        try {
            manager.registerEvents(this, null);
            throw new AssertionError("foreign listener owner admitted");
        } catch (IllegalArgumentException expected) { }
        var tick = scheduler.runTask(this, () -> {
            taskRuns++;
            if (manager.getPermission("vault.update") != null) throw new AssertionError("permission exists");
            var named = new org.bukkit.permissions.Permission("vault.update");
            named.setDefault(org.bukkit.permissions.PermissionDefault.OP);
            manager.addPermission(named);
            var disabled = scheduler.runTaskTimerAsynchronously(this, this, 0, 432000);
            if (disabled.isSync() || !disabled.isCancelled() || disabled.getOwner() != this)
                throw new AssertionError("timer scheduled rather than neutralized");
            try {
                scheduler.runTaskTimerAsynchronously(this, this, 0, 432000);
                throw new AssertionError("second inactive timer admitted");
            } catch (UnsupportedOperationException expected) { }
            if (manager.getPermission("vault.update") != named) throw new AssertionError("permission identity");
            try {
                manager.addPermission(named);
                throw new AssertionError("duplicate permission admitted");
            } catch (IllegalArgumentException expected) { }
            getServer().getScheduler().runTask(this, () -> taskRuns++);
        });
        if (!tick.isSync() || tick.getOwner() != this) throw new AssertionError("task identity");
        var cancelled = scheduler.runTask(this, () -> { throw new AssertionError("cancelled task ran"); });
        cancelled.cancel();
        if (!cancelled.isCancelled()) throw new AssertionError("task not cancelled");
        try {
            scheduler.runTaskTimerAsynchronously(this, () -> {}, 1, 1);
            throw new AssertionError("async timer admitted");
        } catch (UnsupportedOperationException expected) { }
        var services = getServer().getServicesManager();
        services.register(java.util.function.Supplier.class,
            (java.util.function.Supplier<String>) () -> "owned permission service", this,
            org.bukkit.plugin.ServicePriority.Normal);
        getCommand("vault-info").setExecutor((sender, command, label, args) -> {
            if ("vault-report".equals(label)) {
                if (!java.util.Arrays.equals(args, new String[] {"alpha beta", "", "снег"}))
                    throw new AssertionError("exact second-label arguments");
                echoCalls++;
                sender.sendMessage(label + ": " + args.length);
                args[0] = "changed";
                return true;
            }
            var service = getServer().getServicesManager().load(java.util.function.Supplier.class);
            sender.sendMessage((String) service.get());
            teardownTask = getServer().getScheduler().runTask(this,
                () -> { throw new AssertionError("teardown task ran"); });
            return true;
        });
        getCommand("vault-report").setExecutor(getCommand("vault-info").getExecutor());
        getCommand("vault-convert").setExecutor((sender, command, label, args) -> {
            throw new AssertionError("Unexposed command invoked");
        });
    }
    @Override public void onDisable() {
        if (stage++ != 2 || isEnabled() || getCommand("vault-info") != null)
            throw new AssertionError("disable order");
        getServer().getServicesManager().unregisterAll(this);
        getServer().getScheduler().cancelTasks(this);
        if (teardownTask != null && !teardownTask.isCancelled()) throw new AssertionError("task survived disable");
    }
}
"""


def copy_pinned(src, dst, sha):
    # Compile and launch only from the same private copied bytes that were verified.
    with src.open("rb") as file:
        raw = file.read(32 * 1024 * 1024 + 1)
    if len(raw) > 32 * 1024 * 1024 or hashlib.sha256(raw).hexdigest() != sha:
        raise SystemExit(f"pin mismatch: {src.name}")
    dst.write_bytes(raw)
    return dst


# This entry point has no caller-supplied main class, plugin archive or JVM flags.
def isolated_owned(root, outer, supervisor):
    base = Path(__file__).resolve().parent
    guards = runpy.run_path(str(base / "test-paper-pinned-vault.py"))
    guards["arm_parent_death"](supervisor)
    root_info = root.lstat()
    if (root.parent != Path("/tmp") or not root.name.startswith("morecore-paper-owned-")
            or not stat.S_ISDIR(root_info.st_mode) or stat.S_IMODE(root_info.st_mode) != 0o700
            or root_info.st_uid != os.getuid() or root.resolve(strict=True) != root
            or {p.name for p in root.iterdir()} != {"dev", "tmp", "probe", "lib", "lib64"}):
        raise SystemExit("Expected private fixed owned stage")
    probe = root / "probe"
    if (probe.is_symlink() or not probe.is_dir()
            or {p.name for p in probe.iterdir()} != {"host", "witness", "BootstrapWitness.java",
                "paper.jar", "data", "bStats", *DEPENDENCIES}
            or any(p.is_symlink() for p in probe.iterdir())
            or any(not (root / name).is_dir() or (root / name).is_symlink()
                for name in ("dev", "tmp"))
            or any(not (root / name).is_symlink()
                or os.readlink(root / name) != f"usr/{name}" for name in ("lib", "lib64"))):
        raise SystemExit("Unexpected owned stage contents")
    guards["PROFILE"]["require_isolated"](outer)
    if any(stat.S_ISSOCK(os.fstat(fd).st_mode) for fd in (0, 1, 2)):
        raise SystemExit("Inherited socket on stdio")
    for fd in (int(name) for name in os.listdir("/proc/self/fd") if int(name) > 2):
        try:
            os.fstat(fd)
        except OSError:
            continue
        raise SystemExit(f"Inherited descriptor: {fd}")
    env = guards["ENV"]
    jre = guards["JRE"]

    def mount(*args):
        subprocess.run(["/usr/bin/mount", *args], env=env, check=True, timeout=5)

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
    paths = ["/probe/host", "/probe/paper.jar", *[f"/probe/{name}" for name in DEPENDENCIES]]
    os.chroot(root)
    os.chdir("/probe")
    os.execve("/usr/bin/setpriv", ["setpriv", "--bounding-set=-all", "--inh-caps=-all",
               "--ambient-caps=-all", "--no-new-privs", f"{jre}/bin/java", "-XX:-UsePerfData",
               "-Djava.io.tmpdir=/tmp", "-Duser.home=/tmp", "-cp", ":".join(paths),
               "PaperOwnedBootstrapProbe", "/probe/witness", "/probe/owned-placeholder.jar",
               "/probe/data"], env)


def launch_isolated(root, base):
    guards = runpy.run_path(str(base / "test-paper-pinned-vault.py"))
    def run_child():
        return subprocess.run(
            ["/usr/bin/unshare", "-Urnm", "/usr/bin/python3", "-I", str(Path(__file__).resolve()),
             "--isolated-child", str(root), os.readlink("/proc/self/ns/net"), str(os.getpid())],
            env=guards["ENV"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, close_fds=True, preexec_fn=guards["inherit_parent_death"](),
            check=False, timeout=30, text=True,
        )

    # Check the real child's private-stage boundary before its network/Java probes.
    extra = root / "probe" / "unexpected.fixture"
    with extra.open("x", encoding="utf-8"):
        pass
    try:
        rejected = run_child()
        if rejected.returncode != 1 or rejected.stdout.splitlines() != ["Unexpected owned stage contents"]:
            raise SystemExit(f"Unexpected malformed-stage result: {rejected.returncode}: {rejected.stdout}")
    finally:
        extra.unlink()
    print("PASS: fixed owned child rejected unexpected staged entry")
    result = run_child()
    print(result.stdout, end="")
    result.check_returncode()
    if sum(line.startswith("PASS: fresh net:[") and line.endswith(", only loopback, IPv4/IPv6 unreachable")
           for line in result.stdout.splitlines()) != 1:
        raise SystemExit("Missing exact offline namespace proof")
    marker = "PASS: same owned Paper constructor and STARTUP callback; grant and listener retired"
    if result.stdout.splitlines().count(marker) != 1:
        raise SystemExit("Missing exact owned STARTUP proof")


def main():
    if sys.argv[1:2] == ["--isolated-child"] and len(sys.argv) == 5:
        isolated_owned(Path(sys.argv[2]), sys.argv[3], int(sys.argv[4]))
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jdk", type=Path)
    parser.add_argument("paper", type=Path)
    parser.add_argument("libs", type=Path)
    parser.add_argument("--startup-abi-only", action="store_true", help="run the owned Paper scheduler/STARTUP witness")
    parser.add_argument("--command-dialogue", action="store_true", help="run the fixed owned stdin dialogue")
    parser.add_argument("--isolated-owned", action="store_true", help="run the fixed owned witness in an offline Linux namespace")
    args = parser.parse_args()
    if args.isolated_owned and (args.startup_abi_only or args.command_dialogue):
        parser.error("select only one fixture mode")
    if args.isolated_owned and (sys.platform != "linux" or args.jdk.resolve() != Path("/usr/lib/jvm/java-21-openjdk-amd64")):
        parser.error("the isolated fixture requires the system Linux JDK21")
    if args.command_dialogue and args.startup_abi_only:
        parser.error("select only one fixture mode")
    base = Path(__file__).resolve().parent
    javac = args.jdk.resolve() / "bin" / ("javac.exe" if os.name == "nt" else "javac")
    java = args.jdk.resolve() / "bin" / ("java.exe" if os.name == "nt" else "java")
    env = {key: value for key, value in os.environ.items()
           if key not in {"CLASSPATH", "JDK_JAVA_OPTIONS", "JDK_JAVAC_OPTIONS", "JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS"}}
    with tempfile.TemporaryDirectory(prefix="morecore-paper-owned-",
                                     dir="/tmp" if args.isolated_owned else None) as temp:
        root = Path(temp)
        scratch = root
        if args.isolated_owned:
            for directory in ("dev", "tmp", "probe"):
                (root / directory).mkdir()
            for directory in ("lib", "lib64"):
                (root / directory).symlink_to(f"usr/{directory}")
            scratch = root / "probe"
        def run(*cmd):
            if args.isolated_owned and cmd[0] == javac:
                cmd = (java, "-XX:-UsePerfData", "-m", "jdk.compiler/com.sun.tools.javac.Main", *cmd[1:])
            kwargs = {"env": env}
            if args.isolated_owned:
                guards = runpy.run_path(str(base / "test-paper-pinned-vault.py"))
                kwargs = {"env": {"PATH": "/usr/bin:/bin", "LANG": "C", "HOME": str(root)},
                          "stdin": subprocess.DEVNULL, "close_fds": True,
                          "preexec_fn": guards["inherit_parent_death"]()}
            subprocess.run([str(x) for x in cmd], cwd=scratch, check=True, timeout=30, **kwargs)

        paper = copy_pinned(args.paper, scratch / "paper.jar", PAPER_SHA256)
        libs = [copy_pinned(args.libs / name, scratch / name, pin) for name, pin in DEPENDENCIES.items()]
        cp = os.pathsep.join(map(str, [paper, *libs]))
        out = scratch / "host"
        if args.startup_abi_only:
            run(javac, "-proc:none", "-cp", cp, "-d", out, base / "PaperOwnedStartupWitness.java")
            services = out / "META-INF" / "services"
            services.mkdir(parents=True)
            (services / "io.papermc.paper.ServerBuildInfo").write_text(
                "PaperOwnedStartupWitness$BuildInfo\n", encoding="utf-8")
            run(java, "-XX:-UsePerfData", "-cp", os.pathsep.join([str(out), cp]), "PaperOwnedStartupWitness")
            return
        witness = scratch / "witness"
        witness.mkdir()
        src = scratch / "BootstrapWitness.java"
        src.write_text(WITNESS, encoding="utf-8")
        run(javac, "-proc:none", "-cp", cp, "-d", out, base / "PaperLifecycleCapability.java",
            base / "PaperOwnedConfiguredLoader.java", base / "PaperOwnedBootstrapProbe.java",
            base / "BukkitServicesHost.java", base / "BukkitCommandsHost.java", base / "PaperOwnedTickScheduler.java",
            base / "PaperOwnedPluginManager.java")
        run(javac, "-proc:none", "-cp", cp, "-d", witness, src)
        services = out / "META-INF" / "services"
        services.mkdir(parents=True)
        for iface, provider in (("org.bukkit.plugin.PluginLoader", "InertPluginLoader"),
                                ("io.papermc.paper.ServerBuildInfo", "BuildInfo")):
            (services / iface).write_text(f"PaperOwnedBootstrapProbe${provider}\n", encoding="utf-8")
        (scratch / "data").mkdir()
        (scratch / "bStats").mkdir()
        (scratch / "data" / "config.yml").write_text("update-check: false\n", encoding="utf-8")
        (scratch / "bStats" / "config.yml").write_text(
            "enabled: false\nserverUuid: '00000000-0000-4000-8000-000000000001'\n", encoding="utf-8")
        if args.isolated_owned:
            launch_isolated(root, base)
            return
        run(java, "-cp", os.pathsep.join([str(out), cp]), "PaperOwnedBootstrapProbe",
            witness, scratch / "owned-placeholder.jar", scratch / "data",
            *(["--command-dialogue"] if args.command_dialogue else []))


if __name__ == "__main__":
    main()
