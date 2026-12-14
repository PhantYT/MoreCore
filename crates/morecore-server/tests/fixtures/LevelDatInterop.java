// Owned offline fixture for the actual Java Edition 1.21.11 NBT and spawn codecs.
import com.mojang.serialization.Dynamic;
import com.mojang.serialization.Lifecycle;
import java.nio.file.Path;
import java.util.Arrays;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.NbtOps;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.Difficulty;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelSettings;
import net.minecraft.world.level.WorldDataConfiguration;
import net.minecraft.world.level.border.WorldBorder;
import net.minecraft.world.level.levelgen.WorldOptions;
import net.minecraft.world.level.storage.PrimaryLevelData;
import net.minecraft.world.level.storage.LevelData.RespawnData;

class LevelDatInterop {
    private static final String WORLD_NAME = "Мир 🌍";
    private static final long SEED = -8_123_456_789_012_345_678L;
    private static final WorldBorder.Settings MOVING_BORDER =
        new WorldBorder.Settings(-133.25, 87.5, 0.75, 4.25, 7, 45, 896.5, 3125L, 384.25);

    private static PrimaryLevelData readWorld(CompoundTag data) {
        var dynamic = new Dynamic<>(NbtOps.INSTANCE, data);
        return PrimaryLevelData.parse(dynamic,
            LevelSettings.parse(dynamic, WorldDataConfiguration.DEFAULT),
            PrimaryLevelData.SpecialWorldProperty.NONE,
            new WorldOptions(SEED, false, false), Lifecycle.stable());
    }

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
                data.putByte("Difficulty", (byte) 3);
                data.putBoolean("DifficultyLocked", true);
                data.putInt("clearWeatherTime", 0);
                data.putInt("rainTime", 740);
                data.putBoolean("raining", true);
                data.putInt("thunderTime", 360);
                data.putBoolean("thundering", true);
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
                var world = readWorld(data);
                if (!world.getRespawnData().equals(expected)
                    || world.getGameTime() != 25003L || world.getDayTime() != 5L
                    || world.getDifficulty() != Difficulty.HARD || !world.isDifficultyLocked()
                    || world.getClearWeatherTime() != 0 || !world.isRaining() || world.getRainTime() != 740
                    || !world.isThundering() || world.getThunderTime() != 360) {
                    throw new AssertionError("Mojang PrimaryLevelData rejected the updated or retained state");
                }
                var withoutDayClock = data.copy();
                withoutDayClock.remove("DayTime");
                if (readWorld(withoutDayClock).getDayTime() != world.getGameTime()) {
                    throw new AssertionError("Expected Mojang to use age for an absent day clock");
                }
            }
            case "verify-imported-overworld-spawn" -> {
                var root = NbtIo.readCompressed(path, NbtAccounter.create(1L << 20));
                var data = root.getCompoundOrEmpty("Data");
                var encoded = data.getCompoundOrEmpty("spawn");
                var world = readWorld(data);
                if (!(data.get("Time") instanceof net.minecraft.nbt.IntTag)
                    || data.contains("DayTime") || world.getGameTime() != 12_345L
                    || world.getDayTime() != world.getGameTime()) {
                    throw new AssertionError("Mojang imported clocks or their source types differ");
                }
                var spawn = RespawnData.CODEC.parse(NbtOps.INSTANCE, encoded).getOrThrow();
                // This Mojang NBT reader normalizes signed zero while constructing FloatTag.
                var expected = RespawnData.of(Level.OVERWORLD, new BlockPos(-8, 63, 24), 27.125f, 0.0f);
                if (!spawn.equals(expected)
                    || !(encoded.get("pos") instanceof net.minecraft.nbt.ListTag)
                    || !(encoded.get("yaw") instanceof net.minecraft.nbt.DoubleTag)
                    || !(encoded.get("pitch") instanceof net.minecraft.nbt.FloatTag)
                    || encoded.contains("SourceOnly")) {
                    throw new AssertionError("Mojang rejected imported Overworld spawn or fields differed");
                }
            }
            case "write-moving-world-border" -> {
                var root = new CompoundTag();
                root.putInt("DataVersion", SharedConstants.getCurrentVersion().dataVersion().version());
                root.put("data", WorldBorder.Settings.CODEC.encodeStart(NbtOps.INSTANCE, MOVING_BORDER).getOrThrow());
                NbtIo.writeCompressed(root, path);
            }
            case "verify-moving-world-border" -> {
                var root = NbtIo.readCompressed(path, NbtAccounter.create(4096));
                var border = WorldBorder.Settings.CODEC.parse(NbtOps.INSTANCE, root.getCompoundOrEmpty("data")).getOrThrow();
                if (root.getIntOr("DataVersion", 0) != 4671 || !border.equals(MOVING_BORDER)) {
                    throw new AssertionError("Mojang rejected moving border or its fields differed: " + border);
                }
            }
            case "verify-world-border-fixture" -> {
                var root = NbtIo.readCompressed(path, NbtAccounter.create(4096));
                var border = net.minecraft.world.level.border.WorldBorder.Settings.CODEC
                    .parse(NbtOps.INSTANCE, root.getCompoundOrEmpty("data")).getOrThrow();
                if (root.getIntOr("DataVersion", 0) != 4671 || border.centerX() != 0.0 || border.centerZ() != 0.0
                    || border.size() != 59_999_968.0 || border.lerpTime() != 0L) {
                    throw new AssertionError("Mojang rejected owned world-border fixture values");
                }
            }
            default -> throw new IllegalArgumentException("Expected write or verify");
        }
    }
}
