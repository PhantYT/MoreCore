import com.mojang.serialization.Lifecycle;
import java.lang.reflect.Proxy;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.WorldGenLevel;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces;

final class WorldgenFortressCorridorTurnsProbe {
    public static void main(String[] args) {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries = VanillaRegistries.createLookup();
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
        registries.lookupOrThrow(Registries.BIOME).listElements()
            .forEach(b -> biomes.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(java.util.List.of(biomes.freeze()));
        var factory = PalettedContainerFactory.create(access);
        var height = LevelHeightAccessor.create(0, 256);
        for (boolean left : new boolean[]{true, false})
        for (var facing : new Direction[]{Direction.NORTH, Direction.SOUTH, Direction.WEST, Direction.EAST}) {
            for (int mode = 0; mode < 5; mode++) {
                var rng = new LegacyRandomSource(42L);
                var b = new BoundingBox(-21,48,29,-17,54,33);
                long constructorSeed = 0;
                while (new LegacyRandomSource(constructorSeed).nextInt(3) == 0) constructorSeed++;
                var constructorRng = new LegacyRandomSource(constructorSeed);
                net.minecraft.world.level.levelgen.structure.StructurePiece piece = left
                    ? new NetherFortressPieces.CastleSmallCorridorLeftTurnPiece(1, constructorRng, b, facing)
                    : new NetherFortressPieces.CastleSmallCorridorRightTurnPiece(1, constructorRng, b, facing);
                var clip = switch (mode) {
                    case 0, 4 -> new BoundingBox(b.minX(),0,b.minZ(),b.maxX(),b.maxY(),b.maxZ());
                    case 1 -> new BoundingBox(-16,b.minY()-1,32,-1,b.maxY(),47);
                    case 2 -> b;
                    default -> new BoundingBox(100,b.minY(),100,115,b.maxY(),115);
                };
                int profile = mode;
                long[] reads = {0, 0xcbf29ce484222325L};
                long[] accum = {0, 0xcbf29ce484222325L};
                var marked = new java.util.ArrayList<BlockPos>();
                var chunk = new net.minecraft.world.level.chunk.ProtoChunk(new ChunkPos(-1,2),
                    net.minecraft.world.level.chunk.UpgradeData.EMPTY,height,factory,null) {
                    @Override public void markPosForPostprocessing(BlockPos p) { marked.add(p.immutable()); }
                };
                var fences = new java.util.ArrayList<BlockPos>();
                var level = (WorldGenLevel) Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                    new Class<?>[]{WorldGenLevel.class}, (p,m,a) -> {
                        if (m.getName().equals("getFluidState")) return net.minecraft.world.level.material.Fluids.EMPTY.defaultFluidState();
                        if (m.getName().equals("getMinY")) return 0;
                        if (m.getName().equals("getBlockState")) {
                            var at = (BlockPos)a[0];
                            if (at.getY() >= b.minY() || at.getY() < 1) throw new AssertionError(at);
                            reads[0]++;
                            for (int word : new int[]{at.getX(),at.getY(),at.getZ()})
                                reads[1] = (reads[1] ^ Integer.toUnsignedLong(word))*0x100000001b3L;
                            if (profile == 4) return Blocks.AIR.defaultBlockState();
                            var layers = new net.minecraft.world.level.block.Block[]{Blocks.AIR, Blocks.LAVA,
                                Blocks.WATER, Blocks.GLOW_LICHEN, Blocks.SEAGRASS, Blocks.TALL_SEAGRASS,
                                Blocks.NETHERRACK};
                            int index = Math.floorMod(at.getX()+at.getZ(), 7) + b.minY()-1-at.getY();
                            return layers[Math.min(index, layers.length-1)].defaultBlockState();
                        }
                        if (m.getName().equals("getChunk")) return chunk;
                        if (!m.getName().equals("setBlock")) throw new AssertionError(m);
                        var pos = (BlockPos)a[0];
                        var state = (BlockState)a[1];
                        if ((pos.getY() >= b.minY() && !clip.isInside(pos)) || (int)a[2] != 2) throw new AssertionError(pos);
                        int kind = state.is(Blocks.NETHER_BRICKS) ? 1 : state.is(Blocks.AIR) ? 0 : -1;
                        if (state.is(Blocks.NETHER_BRICK_FENCE)) {
                            if (state.getValue(net.minecraft.world.level.block.FenceBlock.WATERLOGGED))
                                throw new AssertionError(state);
                            kind = 16;
                            var properties = new java.util.ArrayList<>(java.util.List.of(
                                net.minecraft.world.level.block.FenceBlock.NORTH,
                                net.minecraft.world.level.block.FenceBlock.EAST,
                                net.minecraft.world.level.block.FenceBlock.SOUTH,
                                net.minecraft.world.level.block.FenceBlock.WEST));
                            for (int i=0;i<4;i++) if (state.getValue(properties.get(i))) kind |= 1<<i;
                            fences.add(pos.immutable());
                        }
                        if (state.is(Blocks.NETHER_BRICK_STAIRS)) {
                            var dry = Blocks.NETHER_BRICK_STAIRS.defaultBlockState();
                            var property = net.minecraft.world.level.block.StairBlock.FACING;
                            var orientation = state.getValue(property);
                            if (state != dry.setValue(property, orientation)) throw new AssertionError(state);
                            kind = 32 + switch(orientation) {
                                case NORTH -> 0; case EAST -> 1; case SOUTH -> 2; case WEST -> 3;
                                default -> throw new AssertionError(state);
                            };
                        }
                        if (kind < 0) throw new AssertionError(state);
                        accum[0]++;
                        for (int word : new int[]{pos.getX(),pos.getY(),pos.getZ(),kind})
                            accum[1] = (accum[1] ^ Integer.toUnsignedLong(word))*0x100000001b3L;
                        return true;
                    });
                piece.postProcess(level,null,null,rng,clip,new ChunkPos(-1,2),BlockPos.ZERO);
                if (!fences.equals(marked)) throw new AssertionError(marked);
                System.out.printf("%s %d %d %d %d %d %016x %d %016x %d%n",
                    facing.getName(),mode + (left ? 0 : 5),b.minX(),b.minY(),b.minZ(),accum[0],accum[1],reads[0],reads[1],marked.size());
            }
        }
    }
}
