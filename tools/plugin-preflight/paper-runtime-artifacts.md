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
