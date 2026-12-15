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

final class WorldgenFortressFirstExpansionProbe {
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
                for (String mode : new String[]{"normal", "first-blocked", "all-blocked"}) {
                    var r = new WorldgenRandom(new LegacyRandomSource(0));
                    r.setLargeFeatureSeed(seed, chunk.x, chunk.z);
                    var center = new NetherFortressPieces.StartPiece(r, chunk.getBlockX(2), chunk.getBlockZ(2));
                    var builder = new StructurePiecesBuilder();
                    builder.addPiece(center);
                    center.addChildren(center, builder, r);
                    var pending = center.pendingChildren;
                    require(pending.size() == 3);
                    int popped = r.nextInt(pending.size());
                    var child = pending.remove(popped);
                    require(child.getGenDepth() == 1);
                    var added = new java.util.ArrayList<StructurePiece>();
                    var checks = new int[1];
                    child.addChildren(center, new StructurePieceAccessor() {
                        public void addPiece(StructurePiece p) { builder.addPiece(p); added.add(p); }
                        public StructurePiece findCollisionPiece(BoundingBox b) {
                            checks[0]++;
                            if (mode.equals("all-blocked") || mode.equals("first-blocked") && checks[0] == 1) return center;
                            return builder.findCollisionPiece(b);
                        }
                    }, r);
                    require(pending.subList(2, pending.size()).equals(added));
                    out.printf("%s %d %d %d %d %d %d %s %d %d %d", mode, seed, query[0], query[1],
                        chunk.x, chunk.z, popped, BuiltInRegistries.STRUCTURE_PIECE.getKey(child.getType()),
                        checks[0], r.nextInt(), added.size());
                    for (var p : added) {
                        require(p.getGenDepth() == 2);
                        var b = p.getBoundingBox();
                        int extra = 0;
                        String id = BuiltInRegistries.STRUCTURE_PIECE.getKey(p.getType()).toString();
                        if (id.equals("minecraft:nebef")) {
                            var f = p.getClass().getDeclaredField("selfSeed");
                            f.setAccessible(true);
                            extra = f.getInt(p);
                        } else if (id.equals("minecraft:nescrt") || id.equals("minecraft:nesclt")) {
                            var f = p.getClass().getDeclaredField("isNeedingChest");
                            f.setAccessible(true);
                            extra = f.getBoolean(p) ? 1 : 0;
                        }
                        out.printf(" %s %s %d %d %d %d %d %d %d", id, p.getOrientation().getName(), b.minX(), b.minY(), b.minZ(),
                            b.maxX(), b.maxY(), b.maxZ(), extra);
                    }
                    out.println();
                }
            }
        }
    }
}
