"""Attest selected Paper source files, without importing or executing them."""

import argparse
import hashlib
from pathlib import Path


PAPER_COMMIT = "4873e3fb7eb448dfbb5b815a0e3a8c52038af6e1"
MAX_BYTES = 128 * 1024
API = "paper-api/src/main/java/io/papermc/paper/plugin/"
SERVER = "paper-server/src/main/java/io/papermc/paper/plugin/"
EXPECTED = (
    (API + "bootstrap/PluginBootstrap.java",
     "b99e4ef0e6bec3c0433fc3e0eb83591363987b7bd94cec98e0bdae540616535a"),
    (API + "loader/PluginLoader.java",
     "8ce8e35e3603400b5c495e8c7ae6461e171feb7f64fc5fc1e4c67ee3097081c6"),
    (API + "provider/util/ProviderUtil.java",
     "06bf18bcf588dfd36b7ad9b8089a237bbace54d4f6d12112cbf6370c5c366911"),
    (SERVER + "provider/type/paper/PaperPluginProviderFactory.java",
     "425d937acf08b06de25278d7674555d72578af7ce1c5a115a1e8a64415c4d60d"),
    (SERVER + "provider/type/paper/PaperPluginParent.java",
     "7ac4fe867b4f0f7581932a7dd07a991473be5a4c0783b05038b8178f219427e5"),
    (SERVER + "storage/BootstrapProviderStorage.java",
     "76e54ef65edf1b052666b033e35b088294019bed4cf47fad80d8a32db95c2b49"),
    (SERVER + "storage/ServerPluginProviderStorage.java",
     "f3390c9a6084281fecea740daaded771f5ddacfc8884e7122eab583a26db5038"),
    (SERVER + "manager/PaperPluginInstanceManager.java",
     "882300cea662ab1b6c5f85113ebd4aa012e54fcc074a04625800f1fcba7e72ce"),
)


def attest(root: Path) -> None:
    root = root.resolve(strict=True)
    for name, expected in EXPECTED:
        source = root / name
        if not source.resolve(strict=True).is_relative_to(root) or not source.is_file():
            raise ValueError(f"{name}: not an ordinary in-tree source file")
        with source.open("rb") as stream:
            data = stream.read(MAX_BYTES + 1)
        if len(data) > MAX_BYTES or hashlib.sha256(data).hexdigest() != expected:
            raise ValueError(f"{name}: exact source digest mismatch")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("paper_source_root", type=Path)
    args = parser.parse_args()
    try:
        attest(args.paper_source_root)
    except (OSError, ValueError) as error:
        parser.exit(1, f"Source attestation refused: {error}\n")
    print(f"Paper source contract: {PAPER_COMMIT}, {len(EXPECTED)} exact files")
    print("Source evidence only: no API binary, class loading or lifecycle execution attested.")


if __name__ == "__main__":
    main()
