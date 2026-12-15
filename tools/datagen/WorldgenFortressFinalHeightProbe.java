// Direct owned native fortress starts and tag observations, not the set's weighted winner.
import net.minecraft.SharedConstants;
import net.minecraft.core.RegistryAccess;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.core.registries.Registries;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces;
import net.minecraft.world.level.levelgen.structure.pieces.StructurePiecesBuilder;
import net.minecraft.world.level.levelgen.structure.StructurePiece;
import net.minecraft.world.level.levelgen.structure.StructurePieceAccessor;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.placement.RandomSpreadStructurePlacement;

final class WorldgenFortressFinalHeightProbe {
    private static void require(boolean valid) {
        if (!valid) throw new AssertionError("unexpected native fortress witness");
    }

    public static void main(String[] args) throws Exception {
        require(args.length == 0);
        var out = System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries = VanillaRegistries.createLookup();
        var structureSet = ResourceKey.create(Registries.STRUCTURE_SET, Identifier.withDefaultNamespace("nether_complexes"));
        var set = registries.lookupOrThrow(Registries.STRUCTURE_SET).getOrThrow(structureSet).value();
        var placement = (RandomSpreadStructurePlacement) set.placement();
        var fortress = set.structures().getFirst().structure();
        require(fortress.unwrapKey().orElseThrow().identifier().toString().equals("minecraft:fortress"));
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST, Identifier.withDefaultNamespace("nether"));
        var biomes = MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator = new NoiseBasedChunkGenerator(biomes,
            registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var heights = LevelHeightAccessor.create(0, 256);
        for (long seed : new long[]{0, 1, 2, 3, 5, 6, 8, 915884948}) {
            var randomState = RandomState.create(registries, NoiseGeneratorSettings.NETHER, seed);
            for (var query : new int[][]{{0,0},{-1,-1},{27,-27},{-27,27},{-28,-28},{56,-85},{112,56},{-170,180}}) {
                var chunk = placement.getPotentialStructureChunk(seed, query[0], query[1]);
                var r = new WorldgenRandom(new LegacyRandomSource(0));
                r.setLargeFeatureSeed(seed, chunk.x, chunk.z);
                var center = new NetherFortressPieces.StartPiece(r, chunk.getBlockX(2), chunk.getBlockZ(2));
                var builder = new StructurePiecesBuilder();
                builder.addPiece(center);
                center.addChildren(center, builder, r);
                int guard=0;
                while (!center.pendingChildren.isEmpty()) {
                    require(++guard <= 2048);
                    center.pendingChildren.remove(r.nextInt(center.pendingChildren.size())).addChildren(center, builder, r);
                }
                var pieces = builder.build().pieces();
                var preY = new int[pieces.size()][2];
                for (int i=0;i<pieces.size();i++) {
                    var b=pieces.get(i).getBoundingBox();
                    preY[i][0]=b.minY();
                    preY[i][1]=b.maxY();
                }
                var bounds=builder.getBoundingBox();
                builder.moveInsideHeights(r,48,70);
                var actual = fortress.value().generate(fortress, Level.NETHER, RegistryAccess.EMPTY,
                    generator, biomes, randomState, null, seed, chunk, 0, heights, biome -> true);
                require(actual.isValid() && actual.getPieces().size()==pieces.size());
                var finalBounds=builder.getBoundingBox();
                int offset=finalBounds.minY()-bounds.minY();
                long hash=0xcbf29ce484222325L;
                for (int i=0;i<pieces.size();i++) {
                    var p=pieces.get(i);
                    var nativePiece=actual.getPieces().get(i);
                    var b=p.getBoundingBox();
                    require(p.getType()==nativePiece.getType() && p.getOrientation()==nativePiece.getOrientation()
                        && b.equals(nativePiece.getBoundingBox()));
                    require(b.minY()==preY[i][0]+offset && b.maxY()==preY[i][1]+offset);
                    for (int c : p.getOrientation().getName().chars().toArray()) hash=feed(hash,c);
                    for (int v : new int[]{b.minX(),b.minY(),b.minZ(),b.maxX(),b.maxY(),b.maxZ()}) hash=feed(hash,v);
                }
                out.printf("%d %d %d %d %d %d %d %d %d %d %d %d %d %d %d %016x %d%n",
                    seed,query[0],query[1],chunk.x,chunk.z,pieces.size(),
                    bounds.minY(),bounds.maxY(),offset,
                    finalBounds.minX(),finalBounds.minY(),finalBounds.minZ(),
                    finalBounds.maxX(),finalBounds.maxY(),finalBounds.maxZ(),hash,r.nextInt());
            }
        }
    }

    private static long feed(long hash,int value) {
        return (hash ^ Integer.toUnsignedLong(value)) * 0x100000001b3L;
    }
}
