"""Interactive existing J0-1 lifecycle gate for the fixed, owned archive."""
import os
from pathlib import Path
from queue import Queue
import subprocess
import sys
import tempfile
from threading import Thread

jdk = Path(sys.argv[1]).resolve(strict=True)
suffix = ".exe" if os.name == "nt" else ""
here = Path(__file__).resolve().parent
env = {key: os.environ[key] for key in ("SystemRoot",) if key in os.environ}
with tempfile.TemporaryDirectory(prefix="morecore-j0-bootstrap-") as directory:
    subprocess.run([jdk / "bin" / ("javac" + suffix), "-proc:none", "-d", directory,
                    here / "J0LifecycleWorker.java"], check=True, env=env, timeout=30)
    cmd = [jdk / "bin" / ("java" + suffix), "-cp", directory,
           "J0LifecycleWorker", "--fixture-owned-archive-bootstrap"]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, cwd=directory, env=env) as worker:
        q = Queue(maxsize=1)

        def read():
            while True:
                reply = worker.stdout.readline(128)
                q.put(reply, timeout=5)
                if not reply:
                    return

        reader = Thread(target=read, daemon=True)
        reader.start()
        try:
            for request, reply in [
                ("HELLO J0-1", "OK READY"),
                ("LOAD", "OK LOAD"),
                ("ENABLE", "OK ENABLE"),
                ("REGISTERED", "OK REGISTERED ping"),
                ("SERVICE permissions", "OK SERVICE permissions"),
                ("COMMAND foreign", "ERR COMMAND"),
                ("SERVICE permissions check", "OK SERVICE permissions allowed"),
                ("COMMAND ping", "OK COMMAND pong"),
                ("SERVICE permissions", "OK SERVICE permissions"),
                ("DISABLE", "OK DISABLE"),
                ("REGISTERED", "OK REGISTERED"),
                ("SERVICE permissions", "ERR STATE"),
                ("SERVICE permissions check", "ERR STATE"),
                ("COMMAND ping", "ERR STATE"),
                ("STOP", "OK STOP"),
            ]:
                worker.stdin.write((request + "\n").encode("ascii"))
                worker.stdin.flush()
                assert q.get(timeout=5) == (reply + "\n").encode("ascii"), request
            assert worker.wait(timeout=5) == 0
            assert q.get(timeout=5) == b""
            assert worker.stderr.read(128) == b""
        finally:
            if worker.poll() is None:
                worker.kill()
                worker.wait(timeout=5)
print("PASS J0-1 owned archive bootstrap: interactive service and command, both revoked at disable.")
