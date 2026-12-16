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
