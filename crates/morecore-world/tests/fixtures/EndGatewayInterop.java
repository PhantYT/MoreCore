// Owned offline fixture for the actual Java Edition 1.21.11 End gateway block entity.
import java.nio.file.Files;
import java.nio.file.Path;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.entity.BlockEntity;
import net.minecraft.world.level.block.entity.TheEndGatewayBlockEntity;
import net.minecraft.world.level.chunk.storage.RegionFile;
import net.minecraft.world.level.chunk.storage.RegionFileVersion;
import net.minecraft.world.level.chunk.storage.RegionStorageInfo;

class EndGatewayInterop {
    private static CompoundTag gateway(BlockPos at, BlockPos exit, boolean exact, RegistryAccess registries) {
        var entity = new TheEndGatewayBlockEntity(at, Blocks.END_GATEWAY.defaultBlockState());
        entity.setExitPosition(exit, exact);
        return entity.saveWithFullMetadata(registries);
    }

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var chunk = new ChunkPos(-33, 7);
        var exact = new BlockPos(-525, 64, 117);
        var nonExact = new BlockPos(-517, 70, 124);
        var exactExit = new BlockPos(-1337, 70, 1024);
        var nonExactExit = new BlockPos(330, 80, -450);
        var registries = RegistryAccess.fromRegistryOfRegistries(BuiltInRegistries.REGISTRY);
        var path = Path.of(args[1]);
        var info = new RegionStorageInfo("owned-end-gateway", Level.END, "chunk");
        var expected = new ListTag();
        expected.add(0, gateway(exact, exactExit, true, registries));
        expected.add(1, gateway(nonExact, nonExactExit, false, registries));
        try (var region = new RegionFile(info, path, path.getParent(), RegionFileVersion.VERSION_DEFLATE, true)) {
            switch (args[0]) {
                case "write" -> {
                    var image = Path.of(args[2]);
                    if (Files.size(image) > (1 << 20)) throw new IllegalArgumentException("Invalid fixture size");
                    var root = NbtIo.read(image);
                    root.put("block_entities", expected);
                    try (var output = region.getChunkDataOutputStream(chunk)) {
                        NbtIo.write(root, output);
                    }
                }
                case "verify" -> {
                    try (var input = region.getChunkDataInputStream(chunk)) {
                        if (input == null) throw new AssertionError("Missing End gateway chunk");
                        var root = NbtIo.read(input, NbtAccounter.create(1L << 20));
                        var records = root.getListOrEmpty("block_entities");
                        if (!records.equals(expected)) throw new AssertionError("Gateway NBT changed");
                        var locations = new BlockPos[]{exact, nonExact};
                        for (int i = 0; i < locations.length; i++) {
                            var entity = BlockEntity.loadStatic(locations[i], Blocks.END_GATEWAY.defaultBlockState(),
                                records.getCompoundOrEmpty(i), registries);
                            if (!(entity instanceof TheEndGatewayBlockEntity)
                                || !entity.saveWithFullMetadata(registries).equals(expected.get(i))) {
                                throw new AssertionError("Java did not rehydrate expected gateway at " + locations[i]);
                            }
                        }
                    }
                }
                default -> throw new IllegalArgumentException("Expected write or verify");
            }
        }
    }
}
