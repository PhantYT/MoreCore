// Test helper. Runs against the real, Mojang-mapped 1.21.11 classes supplied as a classpath.
// Does not launch a server or access a user's world.
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Random;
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

    // Valid named NBT larger than an inline allocation even after deflate.
    private static final int EXTERNAL_BYTES = 1_100_000;
    private static byte[] externalBytes() {
        var bytes = new byte[EXTERNAL_BYTES];
        new Random(0x4d43414eL).nextBytes(bytes);
        return bytes;
    }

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
                case "write-external" -> {
                    try (var output = new DataOutputStream(region.getChunkDataOutputStream(target))) {
                        output.writeByte(10); // root compound
                        output.writeUTF("");
                        output.writeByte(7); // byte array
                        output.writeUTF("blob");
                        output.writeInt(EXTERNAL_BYTES);
                        output.write(externalBytes());
                        output.writeByte(0); // compound terminator
                    }
                }
                case "verify-external" -> {
                    try (var stream = region.getChunkDataInputStream(target)) {
                        if (stream == null) throw new AssertionError("Mojang RegionFile lost its external record");
                        var input = new DataInputStream(stream);
                        if (input.readUnsignedByte() != 10 || !input.readUTF().isEmpty()
                            || input.readUnsignedByte() != 7 || !input.readUTF().equals("blob")
                            || input.readInt() != EXTERNAL_BYTES
                            || !Arrays.equals(input.readNBytes(EXTERNAL_BYTES), externalBytes())
                            || input.readUnsignedByte() != 0 || input.read() != -1) {
                            throw new AssertionError("Mojang RegionFile did not decode its unchanged external record");
                        }
                    }
                    try (var input = region.getChunkDataInputStream(unused)) {
                        if (input == null || !Arrays.equals(input.readNBytes(PAYLOAD.length + 1), PAYLOAD)) {
                            throw new AssertionError("Mojang RegionFile did not decode the Rust-written neighbor");
                        }
                    }
                }
                default -> throw new IllegalArgumentException("Expected write, verify, write-external or verify-external");
            }
        }
    }
}
