# Java 1.21.11 daylight detector reference

This is an external witness only; it does not change MoreCore gameplay or generate
an implementation. Supply an unmodified official Minecraft Java 1.21.11 **bundled
server** JAR. The witness used SHA-256
`f83b8e093865806f931c7e34aae41b177d4c076335263dd124c75d6d65dd1726`.

After accepting Minecraft's EULA, from the repository root:

```sh
python3 tools/datagen/verify-daylight-detector.py /path/to/java /path/to/server.jar --accept-eula > observed.txt
diff -u tools/datagen/daylight-detector-open-sky-1.21.11.txt observed.txt
```

The Python standard-library driver launches an isolated, temporary flat world
on loopback, with no external clients, RCON, plugins or mods. Native commands
set clear weather and freeze daylight time (not world ticks). Two detectors
are placed open to the sky at y=100, one normal and one configured inverted.
After settling at each fixed time, the native console verifies both block-state
powers and the powers of adjacent redstone dust. The driver requires exactly
one matching state for each position, equal detector and dust power, and the
exact requested daytime. Rows contain daytime, normal power, inverted power,
normal dust power, and inverted dust power. Diagnostics go to stderr.

The inverted detector is not simply 15 minus normal output. This records the
behavior of each inversion state, not the player right-click path, a signal
formula, scheduling parity, shade, weather transitions, or other dimensions.


## Native timeline differential

The optional source launcher `DaylightTimelineNative.java` reads the stock
`minecraft:day` timeline via its public API. Run it with JDK 25 and the locally
mapped vanilla Java 1.21.11 game plus its libraries on the classpath:

```sh
java -cp "$MAPPED_1_21_11_CLASSPATH" tools/datagen/DaylightTimelineNative.java > predictions.txt
python3 tools/datagen/verify-daylight-detector.py /path/to/java /path/to/server.jar \
  --accept-eula --timeline-predictions predictions.txt > differential.txt
diff -u tools/datagen/daylight-detector-transitions-1.21.11.txt differential.txt
```

The proposed read-only calculation uses the native public timeline values
`SKY_LIGHT_LEVEL` and `SUN_ANGLE`: truncate `(1 - level) * 15` for inverted
power; for normal power, multiply the remaining sky power by the game's
cosine of the sun angle moved 20% toward the day's nearest solar noon, then
round and clamp to 0–15. This is a candidate formula tested against the
official server, not a pure Rust reimplementation of timeline interpolation
or a claim on any other light environment.

The server checks each predicted transition at the immediately preceding,
exact and following fixed daytime, plus interior, wrap and twilight controls.
All positions are open-sky and clear-weather. Native /tick sprint advances 22
world ticks without advancing daytime, not a wall-clock sleep. The output
contains daytime, two observed powers, two proposed powers, and verdict.


## Native periodic update timing

Use the same server setup with `--periodic` to compare against
`daylight-detector-periodic-1.21.11.txt`. The console freezes world ticking
and steps to an observed game-time multiple of 20. At fixed daytime 12031 it
assigns stale powers 4 and 5 to normal and inverted detectors, respectively.
The values and redstone dust stay stale through offset 19, then reach 6 and 1
at offset 20. Changing fixed daytime to 13015 at offset 27 (without replacing
either detector) leaves 6 and 1 through offset 39 and reaches 2 and 7 at offset
40, only 13 ticks later.

Each read is bracketed by matching native `time query gametime` responses at
the requested step target, and its frozen daytime is verified separately.
The output columns are leg, world-tick offset from the observed anchor,
absolute game-time modulo 20, daytime, the two observed detector powers, and
the two adjacent dust powers. This covers the periodic detector refresh in
the loaded clear-sky fixture, not chunk load, weather, or player right-click
behavior.


## Native direct redstone lamp faces

Run the same server driver with `--direct-lamps` and compare against
`daylight-detector-direct-lamps-1.21.11.txt`. A normal detector directly
touches five lamps (north, south, west, east, and below) in one loaded chunk.
No wire or repeater connects them, and no block covers the source's sky
column. A separate detector has just one lamp immediately above it; this
roof control is not an open-sky case and actually produces 14 at noon
instead of the clear detector's 15.

The test freezes world ticks, advances to exact measured ticks, and verifies
daytime and unchanged game time across each read. At offset 20 after setting
midnight, both sources lose power. All lamps remain lit for offsets 20–23
and release at offset 24. Returning to noon relights the lamps in the same
observed world tick that source power returns, at offset 40. Output columns
are leg, offset from the native anchor, absolute game time modulo 20,
daytime, clear/covered detector powers, and lit flags for north, south, west,
east, below, and the separate roof control. This is native direct lamp
evidence, not a chain, chunk-edge, cancellation, or gameplay wiring claim.
