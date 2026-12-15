// Owned Java 1.21.11 interoperability fixture. No server is started.
import it.unimi.dsi.fastutil.longs.LongOpenHashSet;
import it.unimi.dsi.fastutil.longs.LongSet;
import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import net.minecraft.SharedConstants;
import net.minecraft.core.Direction;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.NbtOps;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.util.SimpleBitStorage;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.storage.RegionFile;
import net.minecraft.world.level.chunk.storage.RegionFileVersion;
import net.minecraft.world.level.chunk.storage.RegionStorageInfo;
import net.minecraft.world.level.chunk.storage.SerializableChunkData;
import net.minecraft.world.level.levelgen.Heightmap;
import net.minecraft.world.level.levelgen.blending.BlendingData;
import net.minecraft.world.level.levelgen.structure.Structure;
import net.minecraft.world.level.levelgen.structure.pieces.StructurePieceSerializationContext;

class StructureReferenceInterop {
    private static final long LAST_UPDATE = 8589934711L;
    private static final long INHABITED = 4294967795L;
    private static final int X = 9, Z = 13, BASE_Y = 56, AXIS_Y = 71, EDIT_Y = 72;

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var lookup = VanillaRegistries.createLookup();
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, com.mojang.serialization.Lifecycle.stable());
        lookup.lookupOrThrow(Registries.BIOME).listElements()
            .forEach(e -> biomes.register(e.key(), e.value(), RegistrationInfo.BUILT_IN));
        var structures = new MappedRegistry<Structure>(
            Registries.STRUCTURE, com.mojang.serialization.Lifecycle.stable());
        lookup.lookupOrThrow(Registries.STRUCTURE).listElements()
            .forEach(e -> structures.register(e.key(), e.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(List.of(biomes.freeze(), structures.freeze()));
        var stronghold = structures.getOrThrow(ResourceKey.create(
            Registries.STRUCTURE, Identifier.withDefaultNamespace("stronghold"))).value();
        var factory = PalettedContainerFactory.create(access);
        var heights = LevelHeightAccessor.create(-64, 384);
        var pos = new ChunkPos(Integer.parseInt(args[2]), Integer.parseInt(args[3]));
        var path = Path.of(args[1]);
        var info = new RegionStorageInfo("structure-reference-interop", Level.OVERWORLD, "chunk");
        var references = new LongOpenHashSet(new long[]{
            ChunkPos.asLong(pos.x - 2, pos.z + 1), ChunkPos.asLong(pos.x + 1, pos.z - 3)
        });
        // Use the actual on-disk pack/unpack methods without constructing a ServerLevel.
        // The empty start map needs neither a resource manager nor a template manager.
        var context = new StructurePieceSerializationContext(null, access, null);
        var pack = SerializableChunkData.class.getDeclaredMethod(
            "packStructureData", StructurePieceSerializationContext.class, ChunkPos.class, Map.class, Map.class);
        pack.setAccessible(true);
        var expectedStructures = (CompoundTag)pack.invoke(null, context, pos, Map.of(), Map.of(stronghold, references));

        var logX = Blocks.OAK_LOG.defaultBlockState().setValue(BlockStateProperties.AXIS, Direction.Axis.X);
        var logZ = Blocks.OAK_LOG.defaultBlockState().setValue(BlockStateProperties.AXIS, Direction.Axis.Z);
        var blending = new BlendingData.Packed(0, 16, Optional.empty());
        var blendingNbt = BlendingData.Packed.CODEC.encodeStart(NbtOps.INSTANCE, blending).getOrThrow();
        try (var region = new RegionFile(info, path, path.getParent(), RegionFileVersion.VERSION_DEFLATE, true)) {
            if (args[0].equals("write")) {
                try (var input = new DataInputStream(Files.newInputStream(Path.of(args[4])))) {
                    var root = NbtIo.read(input, NbtAccounter.create(1L << 22));
                    root.putLong("InhabitedTime", INHABITED);
                    root.put("structures", expectedStructures);
                    root.putLong("LastUpdate", LAST_UPDATE);
                    root.put("blending_data", blendingNbt);
                    var data = SerializableChunkData.parse(heights, factory, root);
                    if (data == null || !data.chunkPos().equals(pos) || block(data, BASE_Y) != Blocks.STONE.defaultBlockState()
                        || block(data, AXIS_Y) != logX || !block(data, EDIT_Y).isAir() || !blending.equals(data.blendingData())
                        || data.lastUpdateTime() != LAST_UPDATE) throw new AssertionError("incorrect fixture terrain");
                    verifyBiomes(data);
                    try (var output = region.getChunkDataOutputStream(pos)) {
                        NbtIo.write(data.write(), output);
                    }
                }
            } else if (args[0].equals("verify")) {
                try (var input = region.getChunkDataInputStream(pos)) {
                    if (input == null) throw new AssertionError("missing edited chunk");
                    var root = NbtIo.read(input, NbtAccounter.create(1L << 22));
                    var data = SerializableChunkData.parse(heights, factory, root);
                    if (data == null || !data.chunkPos().equals(pos) ||
                        data.inhabitedTime() != INHABITED || !data.structureData().equals(expectedStructures))
                        throw new AssertionError("retained structure references or inhabited time changed");
                    if (!blending.equals(data.blendingData()) || !blendingNbt.equals(root.get("blending_data"))
                        || data.lastUpdateTime() != LAST_UPDATE)
                        throw new AssertionError("retained blending bounds or last update changed");
                    var unpack = SerializableChunkData.class.getDeclaredMethod(
                        "unpackStructureReferences", RegistryAccess.class, ChunkPos.class, CompoundTag.class);
                    unpack.setAccessible(true);
                    var decoded = (Map<?, ?>)unpack.invoke(null, access, pos, data.structureData());
                    Object refs = decoded.get(stronghold);
                    if (!(refs instanceof LongSet exact) || !exact.equals(references) || decoded.size() != 1)
                        throw new AssertionError("native registry rejected the references: " + decoded);
                    if (block(data, BASE_Y) != Blocks.STONE.defaultBlockState()
                        || block(data, AXIS_Y) != logZ || block(data, EDIT_Y) != Blocks.POLISHED_ANDESITE.defaultBlockState())
                        throw new AssertionError("native palette did not recover the untouched and edited cells");
                    verifyBiomes(data);
                    var words = data.heightmaps().get(Heightmap.Types.WORLD_SURFACE);
                    if (words == null || new SimpleBitStorage(9, 256, words).get(Z * 16 + X) != EDIT_Y + 1 + 64)
                        throw new AssertionError("changed column's native WORLD_SURFACE is wrong");
                }
            } else throw new IllegalArgumentException("expected write or verify");
        }
    }

    private static void verifyBiomes(SerializableChunkData data) {
        var section = data.sectionData().stream().filter(s -> s.y() == (EDIT_Y >> 4))
            .findFirst().orElseThrow().chunkSection();
        int qx = X >> 2, qy = (EDIT_Y & 15) >> 2, qz = Z >> 2;
        if (!section.getNoiseBiome(qx, qy, qz).is(Biomes.DESERT)
            || !section.getNoiseBiome(qx + 1, qy, qz).is(Biomes.CHERRY_GROVE)
            || !section.getNoiseBiome(qx - 1, qy, qz).is(Biomes.PLAINS))
            throw new AssertionError("mixed biome palette changed or quart coordinates were reordered");
    }

    private static BlockState block(SerializableChunkData data, int y) {
        return data.sectionData().stream().filter(s -> s.y() == (y >> 4)).findFirst().orElseThrow()
            .chunkSection().getBlockState(X, y & 15, Z);
    }
}
