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

final class WorldgenFortressPendingChestProbe {
    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries = VanillaRegistries.createLookup();
        var biomes = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
        registries.lookupOrThrow(Registries.BIOME).listElements()
            .forEach(b -> biomes.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
        var access = new RegistryAccess.ImmutableRegistryAccess(java.util.List.of(biomes.freeze()));
        var factory = PalettedContainerFactory.create(access);
        var height = LevelHeightAccessor.create(0, 256);
        long constructorSeed = 0;
        while (new LegacyRandomSource(constructorSeed).nextInt(3) != 0) constructorSeed++;
        for (boolean left : new boolean[]{true,false})
        for (var dir : new Direction[]{Direction.NORTH,Direction.SOUTH,Direction.WEST,Direction.EAST})
        for (int mode=0;mode<4;mode++) {
            var b = new BoundingBox(-21,48,29,-17,54,33);
            var ctor = new LegacyRandomSource(constructorSeed);
            net.minecraft.world.level.levelgen.structure.StructurePiece piece = left
                 ? new NetherFortressPieces.CastleSmallCorridorLeftTurnPiece(1,ctor,b,dir)
                 : new NetherFortressPieces.CastleSmallCorridorRightTurnPiece(1,ctor,b,dir);
            var flag=piece.getClass().getDeclaredField("isNeedingChest");
            flag.setAccessible(true);
            if (!flag.getBoolean(piece)) throw new AssertionError();
            int x = left ? 3 : 1;
            var expected = switch (dir) {
                case NORTH -> new BlockPos(-21+x,50,30);
                case SOUTH -> new BlockPos(-21+x,50,32);
                case WEST -> new BlockPos(-20,50,29+x);
                case EAST -> new BlockPos(-18,50,29+x);
                default -> throw new AssertionError();
            };
            var chunk = new net.minecraft.world.level.chunk.ProtoChunk(new ChunkPos(-1,2),
                net.minecraft.world.level.chunk.UpgradeData.EMPTY,height,factory,null);
            var entity = new net.minecraft.world.level.block.entity.ChestBlockEntity(expected,Blocks.CHEST.defaultBlockState());
            final int mMode=mode;
            int[] writes={0};
            var level = (WorldGenLevel) Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
                 new Class<?>[]{WorldGenLevel.class}, (p,m,a) -> switch (m.getName()) {
                     case "getMinY" -> 0;
                     case "getChunk" -> chunk;
                     case "getFluidState" -> net.minecraft.world.level.material.Fluids.EMPTY.defaultFluidState();
                     case "getBlockState" -> mMode==2 && expected.equals(a[0]) ? Blocks.CHEST.defaultBlockState() : Blocks.NETHERRACK.defaultBlockState();
                     case "getBlockEntity" -> {
                         if (!expected.equals(a[0])) throw new AssertionError(a[0]);
                         yield mMode==3 ? null : entity;
                     }
                     case "setBlock" -> {
                         if (((BlockState)a[1]).is(Blocks.CHEST)) {
                             if (!expected.equals(a[0]) || !a[2].equals(2) || flag.getBoolean(piece))
                                 throw new AssertionError(a[0]);
                             writes[0]++;
                         }
                         yield true;
                     }
                     default -> throw new AssertionError(m);
                 });
            var rng = new LegacyRandomSource(42L);
            var reference = new LegacyRandomSource(42L);
            long lootSeed = mode<=1 ? reference.nextLong() : 0L;
            var outside = new BoundingBox(100,48,100,115,54,115);
            piece.postProcess(level,null,null,rng,outside,new ChunkPos(-1,2),BlockPos.ZERO);
            if (!flag.getBoolean(piece) || writes[0]!=0) throw new AssertionError();
            var clip = mode==1 ? new BoundingBox(expected.getX(),50,expected.getZ(),expected.getX(),50,expected.getZ()) : b;
            piece.postProcess(level,null,null,rng,clip,new ChunkPos(-1,2),BlockPos.ZERO);
            if (flag.getBoolean(piece) || writes[0]!=(mode==2?0:1)) throw new AssertionError();
            if (mode<=1 && (!net.minecraft.world.level.storage.loot.BuiltInLootTables.NETHER_BRIDGE.equals(entity.getLootTable())
                     || entity.getLootTableSeed()!=lootSeed)) throw new AssertionError();
            if (mode>=2 && entity.getLootTable()!=null) throw new AssertionError();
            piece.postProcess(level,null,null,rng,b,new ChunkPos(-1,2),BlockPos.ZERO);
            if (flag.getBoolean(piece) || writes[0]!=(mode==2?0:1) || rng.nextLong()!=reference.nextLong()) throw new AssertionError();
            System.out.printf("%s %s %d %d %d %d %d %d%n",left?"left":"right",dir.getName(),mode,
                expected.getX(),expected.getY(),expected.getZ(),writes[0],lootSeed);
        }
    }
}
