# Offline Paper artifact pins

This is a static prerequisite check for an eventual owned native Paper lifecycle
fixture. It does not launch Java, enable MoreCore's bridge, contact a network,
download Paperclip dependencies, or prove that a supplied cache is sufficient
to bootstrap Paper. The only official-origin evidence is the operator's
independent, trusted source for the binary hashes; a self-authored manifest
or a matching class name is **not** official provenance. Use exact artifact
hashes for the intended build, not a moving version URL or SNAPSHOT name.

Prepare a POSIX directory containing the pinned Paper distribution jar, pinned
Paper API jar, and a complete explicit cache/ file inventory. Supply a separate
trusted JSON manifest with this shape (the placeholder hashes below are invalid):

    {
      "schema": 1,
      "minecraft": "1.21.11",
      "paper_build": 123,
      "server": {"path": "paper.jar", "sha256": "<64 lowercase hex characters>"},
      "api": {"path": "paper-api.jar", "sha256": "<64 lowercase hex characters>"},
      "cache": [
        {"path": "cache/mojang_1.21.11.jar", "sha256": "<64 lowercase hex characters>"}
      ]
    }

    python3 tools/plugin-preflight/check-paper-runtime-artifacts.py /owned/inputs /trusted/pins.json
    python3 tools/plugin-preflight/test-paper-runtime-artifacts.py

Pins are validated against ordinary no-follow file handles, size limits, SHA-256
and (for server/API) basic ZIP/class role markers. The API markers include the
`JavaPlugin` superclass used by the native fixture. Cache contents must match the
explicit inventory, including directory names; cache blobs are hashed but not
interpreted. Use stable, exclusively controlled artifact directories: checking
the files does not hold a lasting execution lease or freeze outside writers.
The unit tests create synthetic marker ZIPs and verify failure branches; they do
not represent a runnable Paper server or a real API jar. A separate offline
launcher, exact applicable JDK and native run remain outstanding.

## Authentic Paper 1.21.11 build 133: compile only

PaperMC's [official Fill endpoint](https://fill.papermc.io/v3/projects/paper/versions/1.21.11/builds)
publishes the distribution SHA-256. For this exact stable build, the verified
server bundle provides the API and Adventure Key hashes in
`META-INF/libraries.list`, and the Mojang cache source in
`META-INF/download-context`.

| Fixture input | SHA-256 |
| --- | --- |
| `paper.jar` (official `paper-1.21.11-133.jar`) | `2b1e11c038d4ea44d7932c3bbd00c41b120f7e5b7824dd008fdc4dd18e5e8db1` |
| `paper-api.jar` (embedded `paper-api-1.21.11-R0.1-SNAPSHOT.jar`) | `c577b181c11a8674310e56c92a91e31c010b7f04c9bd10b91c3be18374401070` |
| `cache/mojang_1.21.11.jar` | `f83b8e093865806f931c7e34aae41b177d4c076335263dd124c75d6d65dd1726` |
| Adventure Key 4.26.1 (embedded compiler dependency, not a separate pin-manifest input) | `eec172d63db77b40eb7abeeb25f65eedea89bd30264d057b68b12fecb731be5e` |

After preparing the three pinned inputs as above (using build 133), run:

    python3 tools/plugin-preflight/build-paper-native-probe.py --official-paper-133 /owned/inputs /trusted/pins.json /trusted/jdk-25 /new/probe.jar

The compiler uses the verified API snapshot and one independently hash-checked
Adventure Key archive extracted from the verified distribution. This mode does
not accept repinned substitutes or download dependencies. It compiles the owned
probe with a Java 25 target; it does not start Paper, prove the bootstrap cache
is complete, or run the produced plugin.
