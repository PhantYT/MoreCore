#!/usr/bin/env python3
"""Read native Daylight Detector block and adjacent wire power in an owned fixture."""
import argparse
import pathlib
import queue
import re
import socket
import subprocess
import sys
import tempfile
import threading
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("java", type=pathlib.Path)
parser.add_argument("official_1_21_11_server_jar", type=pathlib.Path)
parser.add_argument("--timeline-predictions", type=pathlib.Path,
                    help="compare vanilla detector/dust around all proposed transition instants")
parser.add_argument("--accept-eula", action="store_true", required=True,
                    help="confirm acceptance of Minecraft’s EULA for this disposable server")
args = parser.parse_args()
java, jar = (str(path.resolve(strict=True)) for path in (args.java, args.official_1_21_11_server_jar))
prediction = {}
baseline = (0, 1000, 3000, 6000, 9000, 11500, 12000, 13000, 18000, 23000)
samples = baseline
if args.timeline_predictions:
    for row in args.timeline_predictions.read_text().splitlines():
        t, _, _, normal, inverted = row.split()
        time_index = int(t)
        if time_index in prediction or not (0 <= int(normal) <= 15 and 0 <= int(inverted) <= 15):
            raise ValueError(f"invalid prediction row: {row}")
        prediction[time_index] = (int(normal), int(inverted))
    if list(prediction) != list(range(24000)):
        raise ValueError("prediction must list every daytime tick in order")
    boundaries = [t for t, powers in prediction.items() if powers != prediction[(t - 1) % 24000]]
    samples = sorted({(t + d) % 24000 for t in boundaries for d in (-1, 0, 1)}
                     | set(range(0, 24000, 1277))
                     | {0, 133, 1000, 3000, 6000, 9000, 11500, 11867, 12000,
                        13000, 13670, 18000, 22330, 23000, 23999})
with socket.socket() as reservation:
    reservation.bind(("127.0.0.1", 0))
    port = reservation.getsockname()[1]
with tempfile.TemporaryDirectory(prefix="morecore-daylight-native-") as owned:
    root = pathlib.Path(owned)
    (root / "eula.txt").write_text("eula=true\n")
    (root / "server.properties").write_text(f"""server-ip=127.0.0.1
server-port={port}
online-mode=false
enable-query=false
enable-rcon=false
enable-status=false
level-type=minecraft:flat
generator-settings={{"biome":"minecraft:plains","layers":[{{"block":"minecraft:bedrock","height":1}},{{"block":"minecraft:dirt","height":2}},{{"block":"minecraft:grass_block","height":1}}]}}
generate-structures=false
pause-when-empty-seconds=-1
view-distance=2
simulation-distance=2
level-seed=1
""")
    with subprocess.Popen([java, "-Xms128m", "-Xmx512m", "-XX:ActiveProcessorCount=2",
                           "-Djava.net.useSystemProxies=false", "-Dhttp.proxyHost=127.0.0.1", "-Dhttp.proxyPort=1",
                           "-Dhttps.proxyHost=127.0.0.1", "-Dhttps.proxyPort=1", "-jar", jar, "nogui"], cwd=root, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.STDOUT, text=True, bufsize=1) as proc:
        lines = queue.Queue()
        def relay():
            for line in proc.stdout:
                print(line.rstrip(), file=sys.stderr, flush=True)
                lines.put(line)
            lines.put(None)
        threading.Thread(target=relay, daemon=True).start()

        def wait(pattern, seconds=45):
            deadline = time.monotonic() + seconds
            while time.monotonic() < deadline:
                line = lines.get(timeout=max(0.1, deadline - time.monotonic()))
                if line is None:
                    raise RuntimeError("native server exited before " + pattern)
                if match := re.search(pattern, line):
                    return match
            raise RuntimeError("native server did not emit " + pattern)

        def send(*commands):
            for command in commands:
                proc.stdin.write(command + "\n")
            proc.stdin.flush()

        try:
            wait(r"Done \(", 100)
            send("gamerule minecraft:advance_time false", "gamerule minecraft:advance_weather false",
                 "weather clear", "forceload add 0 0", "fill 0 99 0 11 99 8 minecraft:stone",
                 "setblock 3 100 3 minecraft:daylight_detector[inverted=false]",
                 "setblock 8 100 3 minecraft:daylight_detector[inverted=true]",
                 "setblock 3 100 4 minecraft:redstone_wire", "setblock 8 100 4 minecraft:redstone_wire",
                 "say detector-ready")
            wait("detector-ready")
            mismatches = 0
            for when in samples:
                send(f"time set {when}", "tick sprint 22")
                wait(r"Sprint completed with")
                checks = [(3, 3, "minecraft:daylight_detector", "normal", "inverted=false,"),
                          (8, 3, "minecraft:daylight_detector", "inverted", "inverted=true,"),
                          (3, 4, "minecraft:redstone_wire", "normalwire", ""),
                          (8, 4, "minecraft:redstone_wire", "invertedwire", "")]
                for x, z, block, name, extra in checks:
                    send(*(f"execute if block {x} 100 {z} {block}[{extra}power={strength}] run say detector-row-{when}-{name}-{strength}"
                         for strength in range(16)))
                send("time query daytime", f"say detector-end-{when}")
                seen = {}
                observed_time = None
                while True:
                    m = wait(rf"detector-end-{when}|detector-row-{when}-([a-z]+)-(\d+)|The time is (\d+)")
                    if m[1]:
                        if m[1] in seen:
                            raise RuntimeError(f"duplicate {m[1]}")
                        seen[m[1]] = int(m[2])
                    elif m[3]:
                        observed_time = int(m[3])
                    else:
                        break
                assert observed_time == when, (observed_time, when)
                assert len(seen) == 4 and seen["normal"] == seen["normalwire"] and seen["inverted"] == seen["invertedwire"], seen
                if prediction:
                    actual = (seen["normal"], seen["inverted"])
                    expected = prediction[when]
                    mismatches += actual != expected
                    print(when, *actual, *expected, "exact" if actual == expected else "mismatch", flush=True)
                else:
                    print(when, *(seen[name] for _, _, _, name, _ in checks), flush=True)
            if mismatches:
                raise RuntimeError(f"{mismatches} mismatching native detector samples")
        finally:
            if proc.poll() is None:
                send("stop")
                try:
                    proc.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)
