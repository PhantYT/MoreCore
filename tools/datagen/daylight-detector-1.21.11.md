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
