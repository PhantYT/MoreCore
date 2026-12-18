"""Network-isolated, repo-owned lifecycle probe. Takes only a JDK, never a plugin JAR."""
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile

BASE = Path(__file__).resolve().parent
PROFILE = runpy.run_path(str(BASE / "check-pinned-papi.py"))
NET = runpy.run_path(str(BASE / "test-vault-disabled-profile.py"))
ENV = {"PATH": "/usr/bin:/bin", "LANG": "C", "LC_ALL": "C"}
DONE = "PASS: owned placeholder lifecycle with egress disabled; stock PlaceholderAPI not launched."
OWNED_JAVA = r"""
import java.util.HashMap;
import java.util.Locale;
import java.util.Map;
import java.util.function.Predicate;

public final class OwnedPapiEnvelope {
    interface Expansion { String request(String parameter); }

    static final class Host {
        private enum State { NEW, LOADED, ENABLED, DISABLED }
        private final Map<String, Expansion> local = new HashMap<>();
        private State state = State.NEW;
        private int pending;
        void load() {
            if (state != State.NEW) throw new IllegalStateException();
            state = State.LOADED;
        }
        void enable() {
            if (state != State.LOADED) throw new IllegalStateException();
            state = State.ENABLED;
            pending = 1;
        }
        private void enabled() {
            if (state != State.ENABLED) throw new IllegalStateException();
        }
        boolean register(String key, Expansion owned, Predicate<String> event) {
            enabled();
            if (!key.equals("fixture") || local.containsKey(key) || !event.test(key)) return false;
            enabled(); // A lifecycle callback could have revoked the host.
            local.put(key, owned);
            return true;
        }
        String parse(String value) {
            enabled();
            // Tiny owned witness for only the fixed %id_parameter% form; not a PAPI parser.
            if (!(value.startsWith("%") && value.endsWith("%"))) return value;
            int separator = value.indexOf('_');
            if (separator <= 1) return value;
            var found = local.get(value.substring(1, separator).toLowerCase(Locale.ROOT));
            if (found == null) return value;
            var replacement = found.request(value.substring(separator + 1, value.length() - 1));
            enabled();
            return replacement == null ? value : replacement;
        }
        void disable() {
            state = State.DISABLED;
            pending = 0;
            local.clear();
        }
    }

    private static void require(boolean value) {
        if (!value) throw new AssertionError();
    }
    private static void refused(Runnable attempt) {
        try {
            attempt.run();
            throw new AssertionError("lifecycle not enforced");
        } catch (IllegalStateException expected) { }
    }
    public static void main(String[] args) {
        var host = new Host();
        host.load();
        refused(() -> host.parse("literal"));
        host.enable();
        require(!host.register("fixture", p -> "not-admitted", id -> false));
        require(host.parse("%fixture_value%").equals("%fixture_value%"));
        require(host.register("fixture", p -> p.equals("value") ? "owned-value" : null, id -> true));
        require(host.parse("literal").equals("literal"));
        require(host.parse("%FIXTURE_value%").equals("owned-value"));
        require(host.parse("%fixture_unknown%").equals("%fixture_unknown%"));
        require(host.parse("%missing_value%").equals("%missing_value%"));
        host.disable();
        require(host.pending == 0 && host.local.isEmpty());
        refused(() -> host.parse("%fixture_value%"));

        var revoked = new Host();
        revoked.load();
        revoked.enable();
        refused(() -> revoked.register("fixture", p -> "never-registered", id -> {
            revoked.disable();
            return true;
        }));
        require(revoked.pending == 0 && revoked.local.isEmpty());
        System.out.println("PASS: fixed parse, event veto, reentrant revocation and cleanup on owned Java");
    }
}
"""


def child(outer, java):
    # Fail before any JVM starts unless the kernel namespace/route/egress checks pass.
    NET["require_isolated"](outer)
    # Own the staged source, classpath, and profile from birth. The child never
    # accepts an external classpath or a pre-existing scratch directory.
    with tempfile.TemporaryDirectory(prefix="morecore-papi-owned-") as directory:
        scratch = Path(directory)
        plugins = scratch / "plugins"
        plugins.mkdir(mode=0o700)
        for folder, contents in PROFILE["PROFILE"].items():
            target = plugins / folder
            target.mkdir(mode=0o700)
            config = target / "config.yml"
            config.write_bytes(contents)
            config.chmod(0o600)
        PROFILE["check_profile"](plugins)
        source = scratch / "OwnedPapiEnvelope.java"
        source.write_text(OWNED_JAVA, encoding="utf-8")
        jvm = [java, "-XX:-UsePerfData", "-Duser.home=" + str(scratch), "-Djava.io.tmpdir=" + str(scratch)]
        subprocess.run([*jvm, "-m", "jdk.compiler/com.sun.tools.javac.Main", "-proc:none",
                        "-d", str(scratch), source], cwd=scratch, env=ENV, stdin=subprocess.DEVNULL,
                       close_fds=True, timeout=15, check=True)
        subprocess.run([*jvm, "-cp", str(scratch), "OwnedPapiEnvelope"], cwd=scratch, env=ENV,
                       stdin=subprocess.DEVNULL, close_fds=True, timeout=5, check=True)
    print(DONE)


def main():
    if len(sys.argv) == 4 and sys.argv[1] == "--child":
        child(sys.argv[2], Path(sys.argv[3]).resolve(strict=True))
        return
    if len(sys.argv) != 2 or sys.platform != "linux":
        raise SystemExit("usage: test-papi-owned-envelope.py /absolute/jdk/bin/java (Linux)")
    java = Path(sys.argv[1]).resolve(strict=True)
    outer = os.readlink("/proc/self/ns/net")
    # A same-namespace invocation must fail before attempting to open a JVM.
    try:
        child(outer, java)
    except RuntimeError as err:
        if str(err) != "Not a new loopback-only network namespace":
            raise
    else:
        raise AssertionError("same network namespace admitted")
    subprocess.run(["/usr/bin/unshare", "-Urn", sys.executable, "-I", str(Path(__file__).resolve()),
                    "--child", outer, java], env=ENV, stdin=subprocess.DEVNULL,
                   close_fds=True, timeout=25, check=True)


if __name__ == "__main__":
    main()
