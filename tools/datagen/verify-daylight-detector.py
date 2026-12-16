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

def frozen_clock(send, wait):
    def native_time(kind):
        send(f"time query {kind}")
        return int(wait(r"The time is (\d+)")[1])

    def step_to(target):
        now = native_time("gametime")
        if target < now:
            raise RuntimeError(f"ticking overshot: {now} > {target}")
        if target == now:
            return
        send(f"tick step {target - now}")
        wait(r"Stepping \d+ tick\(s\)")
        for _ in range(100):
            now = native_time("gametime")
            if now == target:
                return
            if now > target:
                raise RuntimeError(f"ticking overshot: {now} > {target}")
            time.sleep(0.02)
        raise RuntimeError(f"native world did not step to {target}")

    return native_time, step_to


def verify_periodic(send, wait):
    native_time, step_to = frozen_clock(send, wait)

    def sample(label, phase, target, daytime, expected):
        before = native_time("gametime")
        exact_daytime = native_time("daytime")
        checks = [(3, 3, "minecraft:daylight_detector", "normal", "inverted=false,"),
                  (8, 3, "minecraft:daylight_detector", "inverted", "inverted=true,"),
                  (3, 4, "minecraft:redstone_wire", "normalwire", ""),
                  (8, 4, "minecraft:redstone_wire", "invertedwire", "")]
        for x, z, block, name, extra in checks:
            send(*(f"execute if block {x} 100 {z} {block}[{extra}power={strength}] run say sample-{name}-{strength}"
                 for strength in range(16)))
        send("say sample-end")
        seen = {}
        while True:
            m = wait(r"sample-end|sample-([a-z]+)-(\d+)")
            if not m[1]:
                break
            if m[1] in seen:
                raise RuntimeError(f"duplicate {m[1]}")
            seen[m[1]] = int(m[2])
        after = native_time("gametime")
        if (before, after, exact_daytime) != (target, target, daytime):
            raise RuntimeError(f"sample {label} not at frozen target: {before}, {after}, {exact_daytime}")
        powers = tuple(seen[name] for _, _, _, name, _ in checks)
        if powers != expected:
            raise RuntimeError(f"sample {label} observed {powers}, expected {expected}")
        print(label, phase, target % 20, daytime, *powers, flush=True)

    send("tick freeze")
    wait(r"The game is frozen")
    initial = native_time("gametime")
    anchor = initial + (-initial % 20)
    step_to(anchor)

    # Seed both values after the known boundary. Freeze protects the
    # stale state until the native block entity gets a world tick.
    send("time set 12031",
         "setblock 3 100 3 minecraft:daylight_detector[inverted=false,power=4]",
         "setblock 8 100 3 minecraft:daylight_detector[inverted=true,power=5]",
         "say detector-stale")
    wait("detector-stale")
    for offset in (0, 1, 18, 19, 20, 21):
        step_to(anchor + offset)
        sample("first-dusk", offset, anchor + offset, 12031,
               (4, 5, 4, 5) if offset < 20 else (6, 1, 6, 1))

    # Move daytime later at a non-boundary, without touching either
    # detector. The following update is global phase rather than 20
    # ticks after time set, placement, or the last sample.
    step_to(anchor + 27)
    send("time set 13015")
    for offset in (27, 38, 39, 40, 41):
        step_to(anchor + offset)
        sample("later-dusk", offset, anchor + offset, 13015,
               (6, 1, 6, 1) if offset < 40 else (2, 7, 2, 7))


def verify_direct_lamps(send, wait):
    native_time, step_to = frozen_clock(send, wait)

    # Five source faces leave its vertical sky column open. The sixth
    # (above the source) is measured on a separate detector and is not
    # eligible as an open-sky consumer.
    lamps = {
        "north": (3, 100, 2),
        "south": (3, 100, 4),
        "west": (2, 100, 3),
        "east": (4, 100, 3),
        "below": (3, 99, 3),
        "roof": (12, 101, 3),
    }
    send("tick freeze")
    wait(r"The game is frozen")
    initial = native_time("gametime")
    setup = initial + (-initial % 20)
    step_to(setup)
    send("fill 11 99 2 13 99 4 minecraft:stone",
         "setblock 12 100 3 minecraft:daylight_detector[inverted=false]",
         *(f"setblock {x} {y} {z} minecraft:redstone_lamp" for x, y, z in lamps.values()),
         "time set 6000", "say lamps-ready")
    wait("lamps-ready")
    # Give freshly placed/light-dirty chunks two real detector opportunities.
    anchor = setup + 40

    def snapshot(label, offset, expected_day, expected_power, expected_lamps, expected_roof_lit):
        target = anchor + offset
        step_to(target)
        before = native_time("gametime")
        day = native_time("daytime")
        for label_pos, (x, y, z) in {"clear": (3, 100, 3), "covered": (12, 100, 3)}.items():
            send(*(f"execute if block {x} {y} {z} minecraft:daylight_detector[inverted=false,power={power}] run say sample-{label_pos}-{power}"
                   for power in range(16)))
        for face, (x, y, z) in lamps.items():
            send(*(f"execute if block {x} {y} {z} minecraft:redstone_lamp[lit={bit}] run say sample-{face}-{num}"
                   for num, bit in enumerate(("false", "true"))))
        send("say sample-end")
        seen = {}
        while True:
            result = wait(r"sample-end|sample-([a-z]+)-(\d+)")
            if not result[1]:
                break
            if result[1] in seen:
                raise RuntimeError(f"duplicate {result[1]}")
            seen[result[1]] = int(result[2])
        after = native_time("gametime")
        if (before, after, day) != (target, target, expected_day):
            raise RuntimeError(f"sample {label} not at frozen target: {before}, {after}, {day}")
        powers = (seen["clear"], seen["covered"])
        lit = tuple(seen[face] for face in lamps)
        if powers != (expected_power, 14 if expected_power else 0) or lit != (expected_lamps,) * 5 + (expected_roof_lit,):
            raise RuntimeError(f"sample {label} saw unexpected clear power/lamps: {powers}, {lit}")
        print(label, offset, target % 20, day, *powers, *lit, flush=True)

    snapshot("noon", 0, 6000, 15, 1, 1)
    step_to(anchor + 1)
    send("time set 18000")
    for offset in (1, 19, 20, 21, 22, 23, 24, 25):
        snapshot("release", offset, 18000, 15 if offset < 20 else 0,
                 int(offset < 24), int(offset < 24))

    step_to(anchor + 27)
    send("time set 6000")
    for offset in (27, 39, 40, 41):
        snapshot("relight", offset, 6000, 0 if offset < 40 else 15,
                 int(offset >= 40), int(offset >= 40))


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("java", type=pathlib.Path)
parser.add_argument("official_1_21_11_server_jar", type=pathlib.Path)
mode = parser.add_mutually_exclusive_group()
mode.add_argument("--periodic", action="store_true", help="measure native 20-world-tick detector refresh")
mode.add_argument("--direct-lamps", action="store_true", help="measure native five open-sky lamp faces and covered top control")
mode.add_argument("--timeline-predictions", type=pathlib.Path,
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
            if args.periodic:
                verify_periodic(send, wait)
            if args.direct_lamps:
                verify_direct_lamps(send, wait)
            mismatches = 0
            for when in (() if args.periodic or args.direct_lamps else samples):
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
