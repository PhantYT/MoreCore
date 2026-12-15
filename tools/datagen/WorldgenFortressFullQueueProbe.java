// Direct owned native fortress starts and tag observations, not the set's weighted winner.
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.Registries;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressPieces;
import net.minecraft.world.level.levelgen.structure.pieces.StructurePiecesBuilder;
import net.minecraft.world.level.levelgen.structure.StructurePiece;
import net.minecraft.world.level.levelgen.structure.StructurePieceAccessor;
import net.minecraft.world.level.levelgen.structure.BoundingBox;
import net.minecraft.world.level.levelgen.structure.placement.RandomSpreadStructurePlacement;

final class WorldgenFortressFullQueueProbe {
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
        for (long seed : new long[]{0, 1, 2, 3, 5, 6, 8, 915884948}) {
            for (var query : new int[][]{{0,0},{-1,-1},{27,-27},{-27,27},{-28,-28},{56,-85},{112,56},{-170,180}}) {
                var chunk = placement.getPotentialStructureChunk(seed, query[0], query[1]);
                var r = new WorldgenRandom(new LegacyRandomSource(0));
                r.setLargeFeatureSeed(seed, chunk.x, chunk.z);
                var center = new NetherFortressPieces.StartPiece(r, chunk.getBlockX(2), chunk.getBlockZ(2));
                var builder = new StructurePiecesBuilder();
                builder.addPiece(center);
                var pieces = new java.util.ArrayList<StructurePiece>();
                var checks = new int[1];
                var accessor = new StructurePieceAccessor() {
                    public void addPiece(StructurePiece p) { builder.addPiece(p); pieces.add(p); }
                    public StructurePiece findCollisionPiece(BoundingBox b) { checks[0]++; return builder.findCollisionPiece(b); }
                };
                center.addChildren(center, accessor, r);
                long popHash = 0xcbf29ce484222325L;
                int popped = 0;
                while (!center.pendingChildren.isEmpty()) {
                    require(++popped <= 2048);
                    var next = center.pendingChildren.remove(r.nextInt(center.pendingChildren.size()));
                    popHash = feed(popHash, pieces.indexOf(next));
                    next.addChildren(center, accessor, r);
                }
                require(popped == pieces.size());
                long pieceHash = 0xcbf29ce484222325L;
                int maxDepth = 0;
                for (var p : pieces) {
                    var id = BuiltInRegistries.STRUCTURE_PIECE.getKey(p.getType()).toString();
                    for (int c : id.chars().toArray()) pieceHash = feed(pieceHash, c);
                    for (int c : p.getOrientation().getName().chars().toArray()) pieceHash = feed(pieceHash, c);
                    maxDepth = Math.max(maxDepth, p.getGenDepth());
                    var b = p.getBoundingBox();
                    int extra = 0;
                    if (id.equals("minecraft:nebef")) {
                        var f = p.getClass().getDeclaredField("selfSeed");
                        f.setAccessible(true);
                        extra = f.getInt(p);
                    } else if (id.equals("minecraft:nescrt") || id.equals("minecraft:nesclt")) {
                        var f = p.getClass().getDeclaredField("isNeedingChest");
                        f.setAccessible(true);
                        extra = f.getBoolean(p) ? 1 : 0;
                    }
                    for (int v : new int[]{p.getGenDepth(),b.minX(),b.minY(),b.minZ(),b.maxX(),b.maxY(),b.maxZ(),extra})
                        pieceHash = feed(pieceHash,v);
                }
                out.printf("%d %d %d %d %d %d %d %d %016x %016x %d%n", seed, query[0],query[1],
                    chunk.x,chunk.z,popped,maxDepth,checks[0],popHash,pieceHash,r.nextInt());
            }
        }
    }

    private static long feed(long hash,int value) {
        return (hash ^ Integer.toUnsignedLong(value)) * 0x100000001b3L;
    }
}
