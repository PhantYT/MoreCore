# Java 1.21.11 daylight detector interaction reference

This standalone witness uses an unmodified official Minecraft Java 1.21.11
bundled server JAR (SHA-256
`f83b8e093865806f931c7e34aae41b177d4c076335263dd124c75d6d65dd1726`)
and the repository's existing Mineflayer dependency as a real local protocol
client. It is not a MoreCore gameplay test.

From the repository root with the usual `tools/bots` dependencies installed,
after accepting Minecraft's EULA:

```sh
python3 tools/datagen/verify-daylight-detector-click.py /path/to/java /path/to/server.jar \
  "$(command -v node)" tools/bots/node_modules --accept-eula > observed.txt
diff -u tools/datagen/daylight-detector-click-1.21.11.txt observed.txt
```

The driver uses a disposable flat Survival world and a single offline,
non-operator client, all on 127.0.0.1. Java HTTP(S) uses an unreachable local
proxy; neither test client nor server requires external connectivity. Mob
spawning is disabled. Noon is fixed with clear weather and open sky. The
driver freezes universe ticking, sets a deliberately stale power of 4 and
confirms its exact state through the native console. Only a native client
main-hand use-block action then toggles the detector. Both client world state
and server console must see the new inversion and detector power; the native
console checks adjacent dust also. The before/after `time query gametime`
must return the same value.

Rows are held item, before inversion, before power, after inversion, after
power, after wire power and world game-time delta. A zero delta demonstrates
that the native detector and dust update without waiting for a periodic
world tick. It does not timestamp the dedicated server's networking loop.
This test does not describe crouch, protected blocks, spectators, other held
items, weather or the steady-state brightness formula.
