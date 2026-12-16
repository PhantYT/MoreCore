#!/usr/bin/env python3
"""Examine native daylight detector right-clicks by a real loopback client while game ticks are frozen."""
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
parser.add_argument("node", type=pathlib.Path)
parser.add_argument("node_modules", type=pathlib.Path)
parser.add_argument("--accept-eula", action="store_true", required=True,
                    help="confirm acceptance of Minecraft’s EULA for this disposable server")
args = parser.parse_args()
java, jar, node, modules = (str(path.resolve(strict=True)) for path in
                            (args.java, args.official_1_21_11_server_jar, args.node, args.node_modules))
client_script = str(pathlib.Path(__file__).with_name("click-client.cjs").resolve(strict=True))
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
spawn-protection=0
spawn-monsters=false
spawn-animals=false
gamemode=survival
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
                 "gamerule minecraft:spawn_mobs false", "weather clear", "time set 6000",
                 "forceload add 0 0", "fill 0 99 0 11 99 8 minecraft:stone",
                 "setblock 3 100 3 minecraft:daylight_detector[inverted=false]",
                 "setblock 3 100 4 minecraft:redstone_wire", "say detector-ready")
            wait("detector-ready")
            with subprocess.Popen([node, client_script, modules, str(port)], cwd=root, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, bufsize=1) as client:
                client_lines = queue.Queue()
                def relay_client():
                    for line in client.stdout:
                        print(line.rstrip(), file=sys.stderr, flush=True)
                        client_lines.put(line)
                    client_lines.put(None)
                threading.Thread(target=relay_client, daemon=True).start()

                def wait_client(expected):
                    while (line := client_lines.get(timeout=20)) is not None:
                        if line.strip() == expected:
                            return
                    raise RuntimeError("local client did not emit " + expected)

                def client_request(action, item, inverted, strength):
                    client.stdin.write(f"{action} {item} {inverted} {strength}\n")
                    client.stdin.flush()
                    wait_client(f"fixture-client-{action}-{item}-{inverted}-{strength}")

                def server_state(label, inversion, strength, dust=True):
                    send(f"execute if block 3 100 3 minecraft:daylight_detector[inverted={inversion},power={strength}] run say found-block-{label}",
                         f"execute if block 3 100 4 minecraft:redstone_wire[power={strength}] run say found-dust-{label}",
                         "time query gametime", f"say end-state-{label}")
                    block_ok = dust_ok = False
                    world_tick = None
                    while True:
                        match = wait(rf"(found-block-{label})|(found-dust-{label})|The time is (\d+)|end-state-{label}")
                        if match[1]:
                            block_ok = True
                        elif match[2]:
                            dust_ok = True
                        elif match[3]:
                            world_tick = int(match[3])
                        else:
                            break
                    assert block_ok and (dust_ok or not dust) and world_tick is not None, (label, block_ok, dust_ok, world_tick)
                    return world_tick

                try:
                    wait_client("fixture-client-ready")
                    send("tp NativeDetector 3.5 100 1.5 0 0")
                    client_request("observe", "empty", "false", 15)
                    send("tick freeze", "list")
                    wait(r"There are 1 of a max of")
                    send("setblock 3 100 3 minecraft:daylight_detector[inverted=false,power=4]")
                    tick = server_state("before-empty", "false", 4, dust=False)
                    client_request("click", "empty", "false", 4)
                    client_request("observe", "empty", "true", 0)
                    assert server_state("after-empty", "true", 0) == tick
                    print("empty false 4 true 0 0 0", flush=True)

                    send("item replace entity NativeDetector weapon.mainhand with minecraft:stick",
                         "setblock 3 100 3 minecraft:daylight_detector[inverted=true,power=4]")
                    assert server_state("before-stick", "true", 4, dust=False) == tick
                    client_request("click", "stick", "true", 4)
                    client_request("observe", "stick", "false", 15)
                    assert server_state("after-stick", "false", 15) == tick
                    print("stick true 4 false 15 15 0", flush=True)
                finally:
                    if client.poll() is None:
                        client.stdin.write("stop\n")
                        client.stdin.flush()
                        try:
                            client.wait(timeout=5)
                        except subprocess.TimeoutExpired:
                            client.kill()
                            client.wait(timeout=5)
        finally:
            if proc.poll() is None:
                send("stop")
                try:
                    proc.wait(timeout=20)
                except subprocess.TimeoutExpired:
                    proc.kill()
                    proc.wait(timeout=5)
