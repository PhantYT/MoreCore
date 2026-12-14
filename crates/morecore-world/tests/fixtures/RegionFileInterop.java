// Test helper. Runs against the real, Mojang-mapped 1.21.11 classes supplied as a classpath.
// Does not launch a server or access a user's world.
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Arrays;
import java.util.Random;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.ListTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.NbtOps;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.chunk.storage.RegionFile;
import net.minecraft.world.level.chunk.storage.RegionFileVersion;
import net.minecraft.world.level.chunk.storage.RegionStorageInfo;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.material.Fluid;
import net.minecraft.world.level.material.Fluids;
import net.minecraft.world.ticks.SavedTick;
import net.minecraft.world.ticks.TickPriority;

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

    private static byte[] readOwnedChunkFixture(String path) throws Exception {
        final int max = 16 * 1024 * 1024;
        try (var input = Files.newInputStream(Path.of(path))) {
            var bytes = input.readNBytes(max + 1);
            if (bytes.length == 0 || bytes.length > max) throw new IllegalArgumentException("Invalid fixture size");
            return bytes;
        }
    }

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        boolean persistedFixture = args[0].equals("write-lz4") || args[0].equals("write-gzip")
            || args[0].equals("verify-nbt") || args[0].equals("unpack-nbt")
            || args[0].equals("write-scheduled-ticks") || args[0].equals("verify-scheduled-ticks");
        var target = persistedFixture
            ? new ChunkPos(Integer.parseInt(args[2]), Integer.parseInt(args[3])) : new ChunkPos(-1, -32);
        var unused = new ChunkPos(-32, -1);
        Path path = Path.of(args[1]);
        var info = new RegionStorageInfo("anvil-interop", Level.OVERWORLD, "chunk");
        var compression = switch (args[0]) {
            case "write-lz4" -> RegionFileVersion.VERSION_LZ4;
            case "write-gzip" -> RegionFileVersion.VERSION_GZIP;
            case "rewrite-multisector" -> RegionFileVersion.VERSION_NONE;
            default -> RegionFileVersion.VERSION_DEFLATE;
        };
        try (RegionFile region = new RegionFile(info, path, path.getParent(), compression, true)) {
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
                case "rewrite-multisector" -> {
                    int length = 12_500;
                    try (var stream = region.getChunkDataInputStream(target)) {
                        if (stream == null) throw new AssertionError("Missing multisector record");
                        var input = new DataInputStream(stream);
                        if (input.readUnsignedByte() != 10 || !input.readUTF().isEmpty()
                            || input.readUnsignedByte() != 7 || !input.readUTF().equals("blob")
                            || input.readInt() != length) {
                            throw new AssertionError("Rust-written multisector NBT header differed");
                        }
                        for (int i = 0; i < length; i++) {
                            if (input.readUnsignedByte() != ((i * 13 + 19) & 255)) {
                                throw new AssertionError("Rust-written multisector payload differed at " + i);
                            }
                        }
                        if (input.readUnsignedByte() != 0 || input.read() != -1) {
                            throw new AssertionError("Rust-written multisector NBT ending differed");
                        }
                    }
                    try (var output = region.getChunkDataOutputStream(target)) {
                        output.write(PAYLOAD);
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
                case "write-lz4", "write-gzip" -> {
                    var bytes = readOwnedChunkFixture(args[4]);
                    try (var output = region.getChunkDataOutputStream(target)) {
                        output.write(bytes);
                    }
                }
                case "write-scheduled-ticks", "verify-scheduled-ticks" -> {
                    var blocks = SavedTick.codec(BuiltInRegistries.BLOCK.byNameCodec());
                    var fluids = SavedTick.codec(BuiltInRegistries.FLUID.byNameCodec());
                    var block = new SavedTick<>(Blocks.OAK_LEAVES,
                        new BlockPos(target.x * 16 + 2, 68, target.z * 16 + 2),
                        -18, TickPriority.EXTREMELY_HIGH);
                    var fluid = new SavedTick<Fluid>(Fluids.WATER,
                        new BlockPos(target.x * 16 + 6, 68, target.z * 16 + 6),
                        21, TickPriority.VERY_LOW);
                    if (args[0].equals("write-scheduled-ticks")) {
                        var root = NbtIo.read(new DataInputStream(
                            new java.io.ByteArrayInputStream(readOwnedChunkFixture(args[4]))),
                            NbtAccounter.create(1L << 20));
                        var blockList = new ListTag();
                        var fluidList = new ListTag();
                        blockList.add(0, blocks.encodeStart(NbtOps.INSTANCE, block).getOrThrow());
                        fluidList.add(0, fluids.encodeStart(NbtOps.INSTANCE, fluid).getOrThrow());
                        root.put("block_ticks", blockList);
                        root.put("fluid_ticks", fluidList);
                        try (var output = region.getChunkDataOutputStream(target)) {
                            NbtIo.write(root, output);
                        }
                    } else {
                        try (var input = region.getChunkDataInputStream(target)) {
                            if (input == null) throw new AssertionError("Missing scheduled-tick chunk");
                            var root = NbtIo.read(input, NbtAccounter.create(1L << 20));
                            var blockList = root.getListOrEmpty("block_ticks");
                            var fluidList = root.getListOrEmpty("fluid_ticks");
                            if (root.getIntOr("xPos", 0) != target.x || root.getIntOr("zPos", 0) != target.z
                                || blockList.size() != 1 || fluidList.size() != 1
                                || !blocks.parse(NbtOps.INSTANCE, blockList.get(0)).getOrThrow().equals(block)
                                || !fluids.parse(NbtOps.INSTANCE, fluidList.get(0)).getOrThrow().equals(fluid)) {
                                throw new AssertionError("Mojang did not recover exact saved block and fluid ticks");
                            }
                        }
                    }
                }
                case "unpack-nbt" -> {
                    final int max = 16 * 1024 * 1024;
                    try (var input = region.getChunkDataInputStream(target)) {
                        if (input == null) throw new AssertionError("Missing world chunk");
                        byte[] bytes = input.readNBytes(max + 1);
                        if (bytes.length == 0 || bytes.length > max) throw new AssertionError("Invalid world chunk size");
                        Files.write(Path.of(args[4]), bytes, java.nio.file.StandardOpenOption.CREATE_NEW);
                    }
                }
                case "verify-nbt" -> {
                    var expected = readOwnedChunkFixture(args[4]);
                    try (var input = region.getChunkDataInputStream(target)) {
                        if (input == null || !Arrays.equals(input.readNBytes(expected.length + 1), expected)) {
                            throw new AssertionError("Mojang RegionFile did not decode expected full chunk NBT");
                        }
                    }
                }
                default -> throw new IllegalArgumentException("Unknown owned RegionFile interop operation");
            }
        }
    }
}
