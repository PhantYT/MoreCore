// Test helper. Runs against the real, Mojang-mapped 1.21.11 classes supplied as a classpath.
// Does not launch a server or access a user's world.
import java.nio.file.Path;
import java.util.Arrays;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.chunk.storage.RegionFile;
import net.minecraft.world.level.chunk.storage.RegionFileVersion;
import net.minecraft.world.level.chunk.storage.RegionStorageInfo;

class RegionFileInterop {
    // An empty compound with the empty root name.
    private static final byte[] PAYLOAD = {10, 0, 0, 0};

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var target = new ChunkPos(-1, -32);
        var unused = new ChunkPos(-32, -1);
        Path path = Path.of(args[1]);
        var info = new RegionStorageInfo("anvil-interop", Level.OVERWORLD, "chunk");
        try (RegionFile region = new RegionFile(info, path, path.getParent(), RegionFileVersion.VERSION_DEFLATE, true)) {
            switch (args[0]) {
                case "write" -> {
                    try (var output = region.getChunkDataOutputStream(target)) {
                        output.write(PAYLOAD);
                    }
                }
                case "verify" -> {
                    try (var input = region.getChunkDataInputStream(target)) {
                        if (input == null || !Arrays.equals(input.readAllBytes(), PAYLOAD)) {
                            throw new AssertionError("Mojang RegionFile did not decode the Rust-written record");
                        }
                    }
                    if (region.hasChunk(unused)) {
                        throw new AssertionError("Unexpected neighboring chunk");
                    }
                }
                default -> throw new IllegalArgumentException("Expected write or verify");
            }
        }
    }
}
