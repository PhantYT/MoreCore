import com.mojang.serialization.Lifecycle;
import java.io.BufferedInputStream;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.commands.arguments.blocks.BlockStateParser;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.Climate;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.chunk.status.ChunkStatus;

/** Rebuild the fixed MoreCore prefix in detached chunks, without generation or disk writes. */
class WorldgenNetherPrefixHydrationProbe {
    private static final String HEADER =
        "morecore-nether-prefix-v1\tminecraft:the_nether\t1.21.11\t0\t0\t-16\t0\t128\t9";
    private record Raster(ChunkPos pos, List<BlockState> blocks, List<Holder<Biome>> biomes) {}

    private static String record(InputStream in) throws IOException {
        var line = new ByteArrayOutputStream(96);
        while (line.size() < 4096) {
            int b = in.read();
            if (b == '\n') return line.toString(StandardCharsets.US_ASCII);
            if (b < 0 || b > 126 || b < 32 && b != '\t') {
                throw new IOException("truncated or non-ASCII raster record");
            }
            line.write(b);
        }
        throw new IOException("raster record exceeds 4096 bytes");
    }

    private static void exact(InputStream in, String expected) throws IOException {
        if (!record(in).equals(expected)) throw new IOException("expected raster record: " + expected);
    }

    private static String field(InputStream in, String tag, int x, int y, int z) throws IOException {
        String prefix = tag + "\t" + x + "\t" + y + "\t" + z + "\t";
        String row = record(in);
        if (!row.startsWith(prefix)) throw new IOException("expected raster coordinate: " + prefix);
        return row.substring(prefix.length());
    }

    private static int index(int x, int y, int z, int width) {
        return (y * width + z) * width + x;
    }

    private static List<Raster> read(Path file, MappedRegistry<Biome> biomes) throws Exception {
        var rasters = new ArrayList<Raster>(9);
        var states = new HashMap<String, BlockState>();
        try (var in = new BufferedInputStream(Files.newInputStream(file))) {
            exact(in, HEADER);
            for (int cz = -17; cz <= -15; cz++) for (int cx = -1; cx <= 1; cx++) {
                exact(in, "chunk\t" + cx + "\t" + cz);
                var blocks = new ArrayList<BlockState>(32768);
                for (int y = 0; y < 128; y++) for (int z = 0; z < 16; z++) for (int x = 0; x < 16; x++) {
                    var value = field(in, "block", cx * 16 + x, y, cz * 16 + z);
                    var state = states.get(value);
                    if (state == null) {
                        state = BlockStateParser.parseForBlock(BuiltInRegistries.BLOCK, value, false).blockState();
                        if (!BlockStateParser.serialize(state).equals(value)) {
                            throw new IOException("noncanonical block state: " + value);
                        }
                        states.put(value, state);
                    }
                    blocks.add(state);
                }
                var holders = new ArrayList<Holder<Biome>>(512);
                for (int y = 0; y < 32; y++) for (int z = 0; z < 4; z++) for (int x = 0; x < 4; x++) {
                    var value = field(in, "biome", cx * 4 + x, y, cz * 4 + z);
                    var identifier = Identifier.parse(value);
                    if (!identifier.toString().equals(value)) throw new IOException("noncanonical biome: " + value);
                    holders.add(biomes.getOrThrow(ResourceKey.create(Registries.BIOME, identifier)));
                }
                rasters.add(new Raster(new ChunkPos(cx, cz), blocks, holders));
            }
            exact(in, "end\t294912\t4608");
            if (in.read() != -1) throw new IOException("extra data after raster footer");
        }
        return rasters;
    }

    public static void main(String[] args) throws Exception {
        if (args.length != 1) throw new IllegalArgumentException("expected one prefix TSV path");
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
        VanillaRegistries.createLookup().lookupOrThrow(Registries.BIOME).listElements()
            .forEach(b -> biomes.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(List.of(biomes.freeze()));
        var factory = PalettedContainerFactory.create(access);
        var rasters = read(Path.of(args[0]), biomes); // Validate all input before allocating chunks.
        var upper = biomes.getOrThrow(ResourceKey.create(Registries.BIOME, Identifier.parse("minecraft:nether_wastes")));
        var height = LevelHeightAccessor.create(0, 256);
        for (var raster : rasters) {
            int bx = raster.pos.getMinBlockX(), bz = raster.pos.getMinBlockZ();
            int qx = bx / 4, qz = bz / 4;
            var chunk = new ProtoChunk(raster.pos, UpgradeData.EMPTY, height, factory, null);
            for (int y = 0; y < 128; y++) for (int z = 0; z < 16; z++) for (int x = 0; x < 16; x++) {
                chunk.setBlockState(new BlockPos(bx + x, y, bz + z), raster.blocks.get(index(x, y, z, 16)));
            }
            chunk.fillBiomesFromNoise((x, y, z, sampler) ->
                y >= 32 ? upper : raster.biomes.get(index(x - qx, y, z - qz, 4)), Climate.empty());
            chunk.setPersistedStatus(ChunkStatus.BIOMES);
            for (int y = 0; y < 256; y++) for (int z = 0; z < 16; z++) for (int x = 0; x < 16; x++) {
                var pos = new BlockPos(bx + x, y, bz + z);
                var expected = y < 128 ? raster.blocks.get(index(x, y, z, 16)) : Blocks.AIR.defaultBlockState();
                if (chunk.getBlockState(pos) != expected) throw new IOException("block readback mismatch at " + pos);
            }
            for (int y = 0; y < 64; y++) for (int z = 0; z < 4; z++) for (int x = 0; x < 4; x++) {
                var expected = y < 32 ? raster.biomes.get(index(x, y, z, 4)) : upper;
                if (!expected.equals(chunk.getNoiseBiome(qx + x, y, qz + z))) {
                    throw new IOException("biome readback mismatch at quart " + (qx + x) + "," + y + "," + (qz + z));
                }
            }
        }
        System.out.println("PASS: detached Nether prefix readback; 294912 blocks, 4608 biome quarts, upper fill checked");
    }
}
