// Owned offline fixture for the actual Java Edition 1.21.11 NBT and spawn codecs.
import java.nio.file.Path;
import java.util.Arrays;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.NbtOps;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.storage.LevelData.RespawnData;

class LevelDatInterop {
    private static final String WORLD_NAME = "Мир 🌍";
    private static final long SEED = -8_123_456_789_012_345_678L;

    public static void main(String[] args) throws Exception {
        if (args.length != 2) throw new IllegalArgumentException("Expected operation and owned file");
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var path = Path.of(args[1]);
        switch (args[0]) {
            case "write" -> {
                var spawn = RespawnData.of(Level.NETHER, new BlockPos(-20, 64, -137), 45.0f, -15.0f);
                var encoded = (CompoundTag) RespawnData.CODEC.encodeStart(NbtOps.INSTANCE, spawn).getOrThrow();
                encoded.putInt("FixtureSpawn", 91);
                var settings = new CompoundTag();
                settings.putLong("seed", SEED);
                var data = new CompoundTag();
                data.putInt("DataVersion", 4671);
                data.putString("LevelName", WORLD_NAME);
                data.putInt("GameType", 0);
                data.putLong("Time", 456L);
                data.putLong("DayTime", 321L);
                data.put("WorldGenSettings", settings);
                data.put("spawn", encoded);
                var root = new CompoundTag();
                root.put("Data", data);
                root.putIntArray("FixtureRoot", new int[]{3, -17});
                NbtIo.writeCompressed(root, path);
            }
            case "verify" -> {
                var root = NbtIo.readCompressed(path, NbtAccounter.create(1L << 20));
                var data = root.getCompoundOrEmpty("Data");
                var encoded = data.getCompoundOrEmpty("spawn");
                var spawn = RespawnData.CODEC.parse(NbtOps.INSTANCE, encoded).getOrThrow();
                var expected = RespawnData.of(Level.END, new BlockPos(-244, 73, 127), 87.5f, 20.25f);
                if (!spawn.equals(expected)
                    || data.getIntOr("DataVersion", 0) != 4671
                    || !data.getStringOr("LevelName", "").equals(WORLD_NAME)
                    || data.getIntOr("GameType", 0) != 1
                    || data.getLongOr("Time", 0) != 25003L
                    || data.getLongOr("DayTime", 0) != 5L
                    || data.getCompoundOrEmpty("WorldGenSettings").getLongOr("seed", 0) != SEED
                    || encoded.getIntOr("FixtureSpawn", 0) != 91
                    || !Arrays.equals(root.getIntArray("FixtureRoot").orElseThrow(), new int[]{3, -17})) {
                    throw new AssertionError("Mojang level.dat spawn or retained fields differ");
                }
            }
            default -> throw new IllegalArgumentException("Expected write or verify");
        }
    }
}
