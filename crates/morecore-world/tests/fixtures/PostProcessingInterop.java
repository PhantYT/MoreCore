// Offline interop fixture, using Mojang's 1.21.11 SerializableChunkData and RegionFile.
// No server or external world is opened.
import it.unimi.dsi.fastutil.shorts.ShortArrayList;
import it.unimi.dsi.fastutil.shorts.ShortList;
import java.io.DataInputStream;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.chunk.storage.RegionFile;
import net.minecraft.world.level.chunk.storage.RegionFileVersion;
import net.minecraft.world.level.chunk.storage.RegionStorageInfo;
import net.minecraft.world.level.chunk.storage.SerializableChunkData;

class PostProcessingInterop {
    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registry = new MappedRegistry<Biome>(
            Registries.BIOME, com.mojang.serialization.Lifecycle.stable());
        VanillaRegistries.createLookup().lookupOrThrow(Registries.BIOME).listElements()
            .forEach(entry -> registry.register(entry.key(), entry.value(), RegistrationInfo.BUILT_IN));
        var factory = PalettedContainerFactory.create(
            new RegistryAccess.ImmutableRegistryAccess(List.of(registry.freeze())));
        var heights = LevelHeightAccessor.create(-64, 384);
        var pos = new ChunkPos(Integer.parseInt(args[2]), Integer.parseInt(args[3]));
        var path = Path.of(args[1]);
        var where = new BlockPos(pos.getMinBlockX() + 2, 68, pos.getMinBlockZ() + 6);
        int section = heights.getSectionIndex(where.getY());
        var info = new RegionStorageInfo("post-processing-interop", Level.OVERWORLD, "chunk");
        var upgradeTag = new CompoundTag();
        var indices = new CompoundTag();
        indices.putIntArray(Integer.toString(section), new int[]{0x462});
        upgradeTag.put("Indices", indices);
        upgradeTag.putByte("Sides", (byte)1);
        var upgrade = new UpgradeData(upgradeTag, heights);
        if (upgrade.isEmpty()) throw new AssertionError("upgrade fixture has no pending work");
        boolean upgradeMode = args[0].endsWith("-upgrade");
        String operation = args[0].replace("-upgrade", "");
        try (var region = new RegionFile(info, path, path.getParent(), RegionFileVersion.VERSION_DEFLATE, true)) {
            if (operation.equals("write")) {
                try (var source = new DataInputStream(Files.newInputStream(Path.of(args[4])))) {
                    var root = NbtIo.read(source, NbtAccounter.create(1L << 22));
                    if (upgradeMode) root.put("UpgradeData", upgrade.write());
                    var parsed = SerializableChunkData.parse(heights, factory, root);
                    if (parsed == null || !parsed.chunkPos().equals(pos)) throw new AssertionError("input");
                    var pending = new ShortList[heights.getSectionsCount()];
                    if (!upgradeMode) pending[section] = ShortArrayList.of(ProtoChunk.packOffsetCoordinates(where));
                    var nativeData = new SerializableChunkData(
                        parsed.containerFactory(), parsed.chunkPos(), parsed.minSectionY(), parsed.lastUpdateTime(),
                        parsed.inhabitedTime(), parsed.chunkStatus(), parsed.blendingData(), parsed.belowZeroRetrogen(),
                        parsed.upgradeData(), parsed.carvingMask(), parsed.heightmaps(), parsed.packedTicks(),
                        pending, parsed.lightCorrect(), parsed.sectionData(), parsed.entities(), parsed.blockEntities(),
                        parsed.structureData());
                    try (var output = region.getChunkDataOutputStream(pos)) {
                        NbtIo.write(nativeData.write(), output);
                    }
                }
            } else if (operation.equals("verify")) {
                try (var input = region.getChunkDataInputStream(pos)) {
                    if (input == null) throw new AssertionError("missing chunk");
                    var root = NbtIo.read(input, NbtAccounter.create(1L << 22));
                    var parsed = SerializableChunkData.parse(heights, factory, root);
                    if (parsed == null || !parsed.chunkPos().equals(pos)) throw new AssertionError("output");
                    if (upgradeMode) {
                        if (parsed.upgradeData().isEmpty() || !parsed.upgradeData().write().equals(upgrade.write()))
                            throw new AssertionError("native pending upgrade data changed");
                        return;
                    }
                    var pending = parsed.postProcessingSections();
                    if (pending.length != heights.getSectionsCount()) throw new AssertionError("queue span");
                    for (int i = 0; i < pending.length; i++) {
                        var cells = pending[i];
                        if (i == section) {
                            if (cells == null || cells.size() != 1 ||
                                !ProtoChunk.unpackOffsetCoordinates(cells.getShort(0), heights.getSectionYFromSectionIndex(i), pos).equals(where))
                                throw new AssertionError("queue cell changed");
                        } else if (cells != null && !cells.isEmpty()) {
                            throw new AssertionError("unexpected queued cell in section " + i);
                        }
                    }
                }
            } else {
                throw new IllegalArgumentException("expected write or verify");
            }
        }
    }
}
