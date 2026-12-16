import java.lang.reflect.Proxy;
import java.util.HashMap;
import java.util.List;
import com.mojang.serialization.Lifecycle;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.block.FenceBlock;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.core.HolderSet;
import net.minecraft.world.level.levelgen.structure.Structure;
import net.minecraft.world.level.levelgen.structure.StructurePiece;
import net.minecraft.world.level.levelgen.structure.StructureStart;
import net.minecraft.world.level.levelgen.structure.pieces.PiecesContainer;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressStructure;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.material.Fluids;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces;

final class WorldgenFortressDryThroneOverlayProbe {
    private static final class UnknownTerrain extends RuntimeException {}
    private static final class SpawnerIntent extends RuntimeException {}

    private static void event(long[] state, BlockPos pos, int type) {
        state[0]++;
        for (int word : new int[]{pos.getX(), pos.getY(), pos.getZ(), type})
            state[1] = (state[1] ^ Integer.toUnsignedLong(word)) * 0x100000001b3L;
    }

    private static int kind(BlockState block) {
        if (block.is(Blocks.AIR)) return 0;
        if (block.is(Blocks.NETHER_BRICKS)) return 1;
        if (!block.is(Blocks.NETHER_BRICK_FENCE) || block.getValue(FenceBlock.WATERLOGGED))
            throw new AssertionError(block);
        return 16 + (block.getValue(FenceBlock.NORTH) ? 1 : 0)
            + (block.getValue(FenceBlock.EAST) ? 2 : 0)
            + (block.getValue(FenceBlock.SOUTH) ? 4 : 0)
            + (block.getValue(FenceBlock.WEST) ? 8 : 0);
    }

    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries = VanillaRegistries.createLookup();
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
        registries.lookupOrThrow(Registries.BIOME).listElements()
            .forEach(b -> biomes.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(List.of(biomes.freeze()));
        var factory = PalettedContainerFactory.create(access);
        var height = LevelHeightAccessor.create(0, 128);
        var fortress = new NetherFortressStructure(new Structure.StructureSettings(HolderSet.empty()));
        for (Direction facing : new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST})
        for (boolean reverse : new boolean[]{false, true})
        for (String mode : new String[]{"dry", "spawner", "unknown"}) {
            boolean unknown = mode.equals("unknown");
            boolean alongX = facing.getAxis() == Direction.Axis.X;
            int xOffset = facing == Direction.EAST ? 5 : 3;
            int zOffset = facing == Direction.SOUTH ? 5 : 3;
            int x = (mode.equals("spawner") ? 15 : 16) - xOffset;
            var expectedSpawner = new BlockPos(x + xOffset,53,zOffset);
            var blocks = new HashMap<BlockPos, BlockState>();
            var clip = new BoundingBox(0, 0, 0, 15, 127, 15);
            long[] write = {0, 0xcbf29ce484222325L};
            int[] observed = {0, 0, 0};
            int[] marks = {0};
            var chunk = new ChunkPos(0, 0);
            var protoChunk = new ProtoChunk(chunk, UpgradeData.EMPTY, height, factory, null) {
                @Override public void markPosForPostprocessing(BlockPos p) {
                    var written = blocks.get(p);
                    if (written == null || !written.is(Blocks.NETHER_BRICK_FENCE)) throw new AssertionError(p);
                    event(write, p, 32);
                    marks[0]++;
                }
            };
            var level = (WorldGenLevel) Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                new Class<?>[]{WorldGenLevel.class}, (p,m,a) -> switch (m.getName()) {
                    case "getMinY" -> 0;
                    case "getFluidState" -> Fluids.EMPTY.defaultFluidState();
                    case "getChunk" -> protoChunk;
                    case "getBlockState" -> {
                        var at = (BlockPos)a[0];
                        var placed = blocks.get(at);
                        if (placed != null) observed[Math.min(kind(placed),2)]++;
                        if (unknown && placed == null) throw new UnknownTerrain();
                        yield placed != null ? placed : at.getY() <= 32
                            ? Blocks.NETHERRACK.defaultBlockState() : Blocks.AIR.defaultBlockState();
                    }
                    case "setBlock" -> {
                        var pos = (BlockPos)a[0];
                        var state = (BlockState)a[1];
                        if (!clip.isInside(pos) || !a[2].equals(2)) throw new AssertionError(pos);
                        if (state.is(Blocks.SPAWNER)) {
                            if (!mode.equals("spawner") || !pos.equals(expectedSpawner))
                                throw new AssertionError(pos);
                            // Stop before any spawner block, entity or tick.
                            throw new SpawnerIntent();
                        }
                        blocks.put(pos.immutable(), state);
                        event(write, pos, kind(state));
                        yield true;
                    }
                    default -> throw new AssertionError(m);
                });
            var throne = new NetherFortressPieces.MonsterThrone(
                1, new BoundingBox(x,48,0,x+(alongX?8:6),55,alongX?6:8), facing);
            var flag = throne.getClass().getDeclaredField("hasPlacedSpawner");
            flag.setAccessible(true);
            if (flag.getBoolean(throne)) throw new AssertionError("unexpected initialized spawner");
            var room = new NetherFortressPieces.RoomCrossing(
                1, new BoundingBox(9,39,0,15,47,6), facing.getOpposite());
            var skipped = new NetherFortressPieces.MonsterThrone(
                1, new BoundingBox(16,54,0,16+(alongX?8:6),61,alongX?6:8), facing) {
                    @Override public void postProcess(WorldGenLevel world, net.minecraft.world.level.StructureManager manager,
                            net.minecraft.world.level.chunk.ChunkGenerator generator, net.minecraft.util.RandomSource random,
                            BoundingBox clip, ChunkPos chunk, BlockPos pivot) {
                        throw new AssertionError("horizontal miss dispatched");
                    }
                };
            List<StructurePiece> pieces = List.of(room, skipped, throne);
            var start = new StructureStart(fortress, chunk, 0,
                new PiecesContainer(List.copyOf(reverse ? pieces.reversed() : pieces)));
            var placementRandom = new LegacyRandomSource(42);
            String stopped = "dry";
            try {
                start.placeInChunk(level,null,null,placementRandom,clip,chunk);
            } catch (UnknownTerrain expected) {
                stopped = "unknown";
            } catch (SpawnerIntent expected) {
                stopped = "spawner";
            }
            if (!stopped.equals(mode)) throw new AssertionError(stopped + " != " + mode);
            if (mode.equals("dry") && flag.getBoolean(throne))
                throw new AssertionError("outside placement was consumed");
            if (placementRandom.nextInt() != new LegacyRandomSource(42).nextInt())
                throw new AssertionError("placement RNG changed");
            if (!stopped.equals("dry")) System.out.printf("%s %d %s%n", facing.getName(), reverse ? 1 : 0, mode);
            else System.out.printf("%s %d dry %d %016x %d %d%n",
                facing.getName(), reverse ? 1 : 0, write[0], write[1], marks[0],
                observed[0] + observed[1] + observed[2]);
        }
    }
}
