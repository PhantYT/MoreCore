// Java 1.21.11 readback of the stdout-only diagnostic NBT (not an Anvil record).
import java.io.ByteArrayInputStream;
import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;

class WorldgenNetherPreviewArtifactProbe {
    public static void main(String[] args) throws Exception {
        if (args.length != 2) throw new AssertionError("expected artifact and existing native light vector");
        var artifact = Path.of(args[0]);
        if (Files.size(artifact) > 1_048_576) throw new AssertionError("oversized diagnostic artifact");
        try (var stream = new DataInputStream(Files.newInputStream(artifact))) {
            var root = NbtIo.read(stream, NbtAccounter.create(2_097_152));
            if (stream.read() != -1 || !root.getStringOr("Format", "").equals("morecore:nether_preview_v1")
                    || root.contains("Status") || root.contains("sections") || root.getIntOr("ChunkX", 0) != -4
                    || root.getIntOr("ChunkZ", 0) != -18 || root.getIntOr("FirstLightSection", 0) != -1
                    || root.getIntOr("LogicalHeight", 0) != 128 || root.getLongOr("Seed", -1) != 0) {
                throw new AssertionError("not the bounded diagnostic envelope");
            }
            var light = root.getByteArray("BlockLightBytes").orElseThrow();
            if (light.length != 18 * 2048) throw new AssertionError("unexpected light length");
            int index = 0, lit = 0;
            for (var line : Files.readAllLines(Path.of(args[1]))) {
                if (!line.startsWith("section ")) continue;
                for (var run : line.split(" ", 5)[4].split(",")) {
                    var parts = run.split(":");
                    int length = Integer.parseInt(parts[0]), value = Integer.parseInt(parts[1], 16);
                    for (int i = 0; i < length; i++, index++) {
                        int actual = (light[index / 2] >>> ((index & 1) * 4)) & 15;
                        if (actual != value) throw new AssertionError("light cell " + index);
                        if (actual != 0) lit++;
                    }
                }
            }
            if (index != 73_728 || lit != 6631) throw new AssertionError("light totals");

            var payload = root.getByteArray("TerrainNbt").orElseThrow();
            try (var nested = new DataInputStream(new ByteArrayInputStream(payload))) {
                var terrain = NbtIo.read(nested, NbtAccounter.create(2_097_152));
                if (nested.read() != -1 || terrain.getIntOr("DataVersion", 0) != 4671
                        || terrain.getIntOr("xPos", 0) != -4 || terrain.getIntOr("zPos", 0) != -18
                        || terrain.getCompoundOrEmpty("Heightmaps").getLongArray("WORLD_SURFACE").isEmpty()) {
                    throw new AssertionError("terrain headers");
                }
                var sections = terrain.getListOrEmpty("sections");
                if (sections.size() != 16) throw new AssertionError("terrain height");
                int lava = 0;
                for (int y = 0; y < 16; y++) {
                    var section = sections.getCompoundOrEmpty(y);
                    if (section.getByteOr("Y", (byte) -1) != y || !section.contains("biomes")) {
                        throw new AssertionError("section metadata");
                    }
                    var states = section.getCompoundOrEmpty("block_states");
                    var palette = states.getListOrEmpty("palette");
                    if (palette.isEmpty()) throw new AssertionError("empty block palette");
                    if (palette.size() == 1) {
                        if (palette.getCompoundOrEmpty(0).getStringOr("Name", "").equals("minecraft:lava")) lava += 4096;
                    } else {
                        int bits = Math.max(4, Integer.SIZE - Integer.numberOfLeadingZeros(palette.size() - 1));
                        int perWord = 64 / bits;
                        long mask = (1L << bits) - 1;
                        long[] data = states.getLongArray("data").orElseThrow();
                        for (int i = 0; i < 4096; i++) {
                            int at = (int) ((data[i / perWord] >>> ((i % perWord) * bits)) & mask);
                            if (at >= palette.size()) throw new AssertionError("invalid palette index");
                            if (palette.getCompoundOrEmpty(at).getStringOr("Name", "").equals("minecraft:lava")) lava++;
                        }
                    }
                }
                if (lava != 5226) throw new AssertionError("unexpected lava " + lava);
                System.out.printf("Java reopened NBT: %d sections, %d lava, %d lit, %d light cells%n",
                    sections.size(), lava, lit, index);
            }
        }
    }
}
