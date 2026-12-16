# Owned native Paper lifecycle fixture

This fixture is a classic Bukkit plugin, not a Paper bootstrap provider. It uses
only the public JavaPlugin onLoad, onEnable, onDisable and getLogger methods.
It has no dependencies, commands, listeners, network calls or writes of its own.
No real Paper/API binary is bundled. The fixture has not been compiled against
Paper or executed on Paper, and it does not enable MoreCore's bridge.

## Prerequisites and controlled rehearsal

1. Obtain the intended official Paper 1.21.11 distribution jar, matching API jar,
   applicable local JDK and prepared local cache separately. Independently pin the
   binary digests; do not generate trusted pins from unknown inputs. The artifact
   gate rejects missing or mismatched inputs and always stops before compilation
   or launch:

       python3 tools/plugin-preflight/check-paper-native-rehearsal.py /owned/inputs /trusted/pins.json

   Exit 1 means missing/invalid/unverified inputs; exit 2 means pins matched but
   the native workflow was deliberately not started. A static match is not a
   runnable-cache or provenance determination.

2. Only inside a disposable, independently network-isolated owned lab, with
   no host/Internet socket access, use the local JDK's compiler against the
   exact pinned API. Do not fetch missing dependencies or substitute API
   stubs. The compiler helper makes a disposable API snapshot from the same
   bytes it hashes, disables annotation processors, and packages only the
   owned fixture classes and descriptor. It never starts Paper:

       python3 tools/plugin-preflight/build-paper-native-probe.py /owned/inputs /trusted/pins.json "$JDK" "$LAB/MoreCoreNativePaperProbe.jar"

   The output must not already exist. Keep the fixture source, JDK and output
   parent under your control. This helper is not a network sandbox.

   If compilation fails, stop. A passed compilation is not a lifecycle run.

3. Stage a fresh disposable server directory containing the exact verified
   distribution and verified cache using the selected build's expected layout.
   Stage only the fixture in plugins/. Never reuse an existing server's world
   or configuration. The operator must independently handle any applicable
   Paper/Minecraft setup and EULA. Reverify the staged executable/cache bytes
   and enforce OS-level egress isolation before manually starting the server.
   Missing offline inputs are a stop condition, not a reason to allow downloads.

4. Record evidence from the owned server's own log. Require the exact probe
   suffixes "MCORE_NATIVE_PAPER_PROBE onLoad", "MCORE_NATIVE_PAPER_PROBE onEnable",
   then "MCORE_NATIVE_PAPER_PROBE onDisable" once each, in order, with enable
   preceding server-ready and disable after a normal console stop. Require
   clean server shutdown and no probe exception. Missing or duplicate markers,
   unsupported API metadata, boot timeout or abnormal termination are failures.
   Do not interpret helper, stub or MoreCore logs as native Paper results.
