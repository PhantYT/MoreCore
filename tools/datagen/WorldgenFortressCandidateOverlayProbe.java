import java.lang.reflect.Proxy;
import java.util.HashMap;
import java.util.ArrayList;
import java.util.Collection;
import java.util.Map;
import java.util.Comparator;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.resources.RegistryDataLoader;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.tags.TagLoader;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.block.FenceBlock;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.resources.ResourceKey;
import net.minecraft.resources.Identifier;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.structure.Structure;
import net.minecraft.world.level.levelgen.structure.StructurePiece;
import net.minecraft.world.level.levelgen.structure.StructureStart;
import net.minecraft.world.level.levelgen.structure.pieces.PiecesContainer;
import net.minecraft.world.level.levelgen.structure.structures.NetherFortressStructure;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.QuartPos;
import net.minecraft.core.Holder;
import net.minecraft.tags.BlockTags;
import net.minecraft.world.level.LevelAccessor;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.StructureManager;
import net.minecraft.world.level.block.StairBlock;
import net.minecraft.world.level.levelgen.WorldgenRandom;
import net.minecraft.world.level.levelgen.WorldOptions;
import net.minecraft.world.level.levelgen.structure.Structure;
import net.minecraft.world.level.levelgen.structure.StructureStart;
import net.minecraft.world.level.levelgen.structure.placement.RandomSpreadStructurePlacement;
import net.minecraft.world.level.levelgen.structure.templatesystem.StructureTemplateManager;
import net.minecraft.world.level.storage.LevelStorageSource;
import net.minecraft.util.datafix.DataFixers;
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

final class WorldgenFortressCandidateOverlayProbe {
    private record Capture(long events, long hash, int marks, int stairs, int soulSand, int wart,
                          Map<BlockPos, BlockState> blocks, List<BlockPos> positionsMarked) {}
    private record ShapeCapture(long changes, long hash, int stairReads, int cropReads, int seamReads) {}
    private static final class ChestIntent extends RuntimeException {
        final BlockPos pos;
        ChestIntent(BlockPos pos) { this.pos = pos.immutable(); }
    }
    private static final class SpawnerIntent extends RuntimeException {
        final BlockPos pos;
        SpawnerIntent(BlockPos pos) { this.pos = pos.immutable(); }
    }
    private static final class LavaIntent extends RuntimeException {
        final BlockPos pos;
        LavaIntent(BlockPos pos) { this.pos = pos.immutable(); }
    }

    private static void event(long[] state, BlockPos pos, int type) {
        state[0]++;
        for (int word : new int[]{pos.getX(), pos.getY(), pos.getZ(), type})
            state[1] = (state[1] ^ Integer.toUnsignedLong(word)) * 0x100000001b3L;
    }

    private static int kind(BlockState block) {
        if (block.is(Blocks.AIR)) return 0;
        if (block.is(Blocks.NETHER_BRICKS)) return 1;
        if (block == Blocks.SOUL_SAND.defaultBlockState()) return 44;
        if (block == Blocks.NETHER_WART.defaultBlockState()) return 45;
        if (block.is(Blocks.NETHER_BRICK_STAIRS)) {
            var facing = block.getValue(StairBlock.FACING);
            if (block != Blocks.NETHER_BRICK_STAIRS.defaultBlockState().setValue(StairBlock.FACING, facing))
                throw new AssertionError(block);
            return 40 + switch (facing) {
                case NORTH -> 0;
                case EAST -> 1;
                case SOUTH -> 2;
                case WEST -> 3;
                default -> throw new AssertionError(facing);
            };
        }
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
        try (var resources = new MultiPackResourceManager(PackType.SERVER_DATA,
                List.of(ServerPacksSource.createVanillaPackSource()))) {
            var builtIn = RegistryAccess.fromRegistryOfRegistries(BuiltInRegistries.REGISTRY);
            var pending = TagLoader.loadTagsForExistingRegistries(resources, builtIn);
            var registries = RegistryDataLoader.load(resources, TagLoader.buildUpdatedLookups(builtIn, pending),
                RegistryDataLoader.WORLDGEN_REGISTRIES);
            if (args.length == 1 && List.of("--castle-stairs", "--dry-entrance", "--stalk-room", "--balcony", "--dry-turn", "--typed-fence-shapes", "--dry-throne", "--crowded-dry").contains(args[0]))
                runWeightedClips(args[0], registries, builtIn, resources);
            else run(args, registries);
        }
    }

    private static void run(String[] args, RegistryAccess.Frozen registries) {
        var factory = PalettedContainerFactory.create(registries);
        var height = LevelHeightAccessor.create(0, 128);
        var setKey = ResourceKey.create(Registries.STRUCTURE_SET, Identifier.withDefaultNamespace("nether_complexes"));
        var fortress = registries.lookupOrThrow(Registries.STRUCTURE_SET).getOrThrow(setKey).value()
            .structures().getFirst().structure();
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST, Identifier.withDefaultNamespace("nether"));
        var source = MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator = new NoiseBasedChunkGenerator(source,
            registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        boolean fallback = args.length == 1 && args[0].equals("--basalt-fallback");
        if (args.length != (fallback ? 1 : 0)) throw new IllegalArgumentException("expected --basalt-fallback");
        // The native Nether biome-gate witness separately exercises the actual
        // weighted Bastion failure and confirms the 107-piece winning start.
        long seed = fallback ? 915884948L : 0;
        var candidate = fallback ? new ChunkPos(-25, -26) : new ChunkPos(15, 2);
        var randomState = RandomState.create(registries, NoiseGeneratorSettings.NETHER, seed);
        var start = fortress.value().generate(fortress, Level.NETHER, registries,
            generator, source, randomState, null, seed, candidate, 0,
            LevelHeightAccessor.create(0, 256), biome -> {
                var name = biome.unwrapKey().orElseThrow().identifier().getPath();
                if (fallback && !name.equals("basalt_deltas")) throw new AssertionError(name);
                return fortress.value().biomes().contains(biome);
            });
        if (!start.isValid() || start.getPieces().size() != (fallback ? 107 : 129))
            throw new AssertionError("missing native start");
        var bounds = start.getBoundingBox();
        int witnessed = 0;
        boolean refused = false;
        int seenKinds = 0;
        for (int cx = Math.floorDiv(bounds.minX(), 16); cx <= Math.floorDiv(bounds.maxX(), 16); ++cx)
        for (int cz = Math.floorDiv(bounds.minZ(), 16); cz <= Math.floorDiv(bounds.maxZ(), 16); ++cz) {
            var chunk = new ChunkPos(cx, cz);
            var clip = new BoundingBox(chunk.getMinBlockX(), 0, chunk.getMinBlockZ(),
                chunk.getMaxBlockX(), 127, chunk.getMaxBlockZ());
            var selected = start.getPieces().stream().filter(p -> p.getBoundingBox().intersects(clip)).toList();
            int mask = 0;
            for (var p : selected) mask |= pieceMask(p);
            if ((mask & (64 | 256 | 512 | 1024 | 2048 | 4096 | 8192)) != 0) {
                if (!refused) {
                    refused = true;
                    System.out.printf("%d %d %d %d %d %d %d refused%n", seed, candidate.x, candidate.z,
                        cx, cz, start.getPieces().size(), selected.size());
                }
                continue;
            }
            // Keep each newly supported stair clip as a separate exact witness.
            if (selected.isEmpty() || selected.size() > 8
                    || ((mask & 128) == 0 && (mask & ~seenKinds) == 0 && witnessed >= 3))
                continue;
            seenKinds |= mask;
            witnessed++;
            var result = capture(start, generator, factory, height, chunk, clip);
            System.out.printf("%d %d %d %d %d %d %d %d %d %016x %d%n",
                seed, candidate.x, candidate.z, cx, cz, start.getPieces().size(), selected.size(),
                mask, result.events(), result.hash(), result.marks());
        }
        if (!refused || witnessed < 3) throw new AssertionError("insufficient witness clips");
    }

    private static void runWeightedClips(String mode, RegistryAccess.Frozen registries, RegistryAccess.Frozen builtIn,
            MultiPackResourceManager resources) throws Exception {
        var setKey = ResourceKey.create(Registries.STRUCTURE_SET, Identifier.withDefaultNamespace("nether_complexes"));
        var set = registries.lookupOrThrow(Registries.STRUCTURE_SET).getOrThrow(setKey).value();
        var placement = (RandomSpreadStructurePlacement)set.placement();
        var fortress = set.structures().getFirst().structure();
        var bastion = set.structures().getLast().structure();
        var preset = ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST, Identifier.withDefaultNamespace("nether"));
        var source = MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var generator = new NoiseBasedChunkGenerator(source,
            registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
        var factory = PalettedContainerFactory.create(registries);
        var heights = LevelHeightAccessor.create(0, 256);
        var directory = Files.createTempDirectory(Path.of("."), "owned-fortress-clips-");
        try (var access = LevelStorageSource.createDefault(directory.resolve("saves")).createAccess("fixture")) {
            var templates = new StructureTemplateManager(resources, access, DataFixers.getDataFixer(),
                builtIn.lookupOrThrow(Registries.BLOCK));
            // Entrance rows add an explicit native lava position for refusal
            // rows and pair that chunk with another clip of the very same start.
            boolean entrances = mode.equals("--dry-entrance");
            boolean stalkRooms = mode.equals("--stalk-room");
            boolean balconies = mode.equals("--balcony");
            boolean turns = mode.equals("--dry-turn");
            // Turn rows carry the native insertion index, pending flag and
            // optional in-clip chest position that the proxy must never read.
            boolean shapes = mode.equals("--typed-fence-shapes");
            boolean thrones = mode.equals("--dry-throne");
            boolean crowded = mode.equals("--crowded-dry");
            int[][] rows = crowded ? new int[][]{
                    {915884948,-60,49,-61,46}, {915884948,-105,120,-101,122},
                    {0,-64,-106,-64,-107}, {0,-11,97,-7,97}, {0,15,2,20,3}}
                : thrones ? new int[][]{
                    {915884948,-25,-26,-26,-25}, {915884948,-25,-26,-25,-25,-399,65,-392}}
                : shapes ? new int[][]{
                    {915884948,-87,-108,-86,-113}, {915884948,-87,-108,-85,-113}, {915884948,-87,-108,-87,-112},
                    {915884948,-66,0,-59,5}, {915884948,-66,0,-59,6}, {915884948,-93,-35,-96,-38}}
                : turns ? new int[][]{
                    {915884948,-87,-108,-85,-112,35,0}, {915884948,-87,-108,-86,-114,79,1},
                    {915884948,-87,-108,-85,-114,79,1,-1360,60,-1818},
                    {915884948,-93,-35,-95,-36,29,0}, {915884948,-105,120,-100,123,72,1},
                    {915884948,-105,120,-100,122,72,1,-1599,61,1967}}
                : balconies ? new int[][]{
                    {915884948,-60,49,-65,45}, {915884948,-60,49,-64,45}, {915884948,-80,-25,-78,-22},
                    {915884948,-66,0,-59,3}, {915884948,-66,0,-59,4}, {915884948,-93,-35,-95,-38}}
                : stalkRooms ? new int[][]{
                    {915884948,-87,-108,-86,-113}, {915884948,-87,-108,-85,-113}, {915884948,42,-76,39,-76},
                    {915884948,-93,-35,-96,-38}, {915884948,-66,0,-59,5}, {915884948,-35,117,-35,115}}
                : entrances ? new int[][]{
                    {0,-106,-102,-106,-97}, {0,-106,-102,-107,-97,-1701,53,-1545},
                    {0,-64,-106,-63,-110}, {0,-64,-106,-64,-110,-1013,74,-1758}}
                : new int[][]{
                    {915884948,-70,-34,-67,-40}, {915884948,-80,-25,-77,-25}, {915884948,-80,-25,-77,-22},
                    {915884948,-32,7,-30,6}, {0,-11,97,-6,99}, {0,-11,97,-8,99}};
            for (int[] row : rows) {
                long seed = row[0];
                var candidate = new ChunkPos(row[1],row[2]);
                var chunk = new ChunkPos(row[3],row[4]);
                if (!candidate.equals(placement.getPotentialStructureChunk(seed,candidate.x,candidate.z)))
                    throw new AssertionError("not a native spacing candidate");
                var random = RandomState.create(registries, NoiseGeneratorSettings.NETHER, seed);
                var state = generator.createState(registries.lookupOrThrow(Registries.STRUCTURE_SET), random, seed);
                var nativeChunk = new ProtoChunk(candidate, UpgradeData.EMPTY, heights, factory, null);
                var starts = new StructureManager(null, new WorldOptions(seed, true, false), null);
                generator.createStructures(registries, state, starts, nativeChunk, templates, Level.NETHER);
                var start = nativeChunk.getStartForStructure(fortress.value());
                if (start == null || !start.isValid() || nativeChunk.getStartForStructure(bastion.value()) != null)
                    throw new AssertionError("native weighted start was not Fortress");
                var draw = new WorldgenRandom(new LegacyRandomSource(0));
                draw.setLargeFeatureSeed(seed,candidate.x,candidate.z);
                boolean fallback = draw.nextInt(5) >= 2;

                Structure.GenerationContext ctx = new Structure.GenerationContext(registries,generator,source,random,
                    templates,seed,candidate,heights,ignored -> true);
                java.util.function.Function<Structure, String> sampledBiome = piece -> {
                    var stub = piece.findValidGenerationPoint(ctx).orElseThrow().position();
                    return source.getNoiseBiome(QuartPos.fromBlock(stub.getX()), QuartPos.fromBlock(stub.getY()),
                        QuartPos.fromBlock(stub.getZ()), random.sampler()).unwrapKey().orElseThrow().identifier().toString();
                };
                String fortressBiome = sampledBiome.apply(fortress.value());
                String rejectedBiome = "-";
                if (fallback) {
                    rejectedBiome = sampledBiome.apply(bastion.value());
                    if (!rejectedBiome.equals("minecraft:basalt_deltas")) throw new AssertionError(rejectedBiome);
                    var rejected = bastion.value().generate(bastion, Level.NETHER, registries, generator, source,
                        random, templates, seed, candidate, 0, heights, bastion.value().biomes()::contains);
                    if (rejected.isValid()) throw new AssertionError("native Bastion did not refuse");
                }
                var clip = new BoundingBox(chunk.getMinBlockX(), 0, chunk.getMinBlockZ(),
                    chunk.getMaxBlockX(), 127, chunk.getMaxBlockZ());
                var all = start.getPieces();
                var indices = new ArrayList<String>();
                var balconyOrientations = new ArrayList<String>();
                int mask = 0;
                for (int i = 0; i < all.size(); i++) {
                    if (!all.get(i).getBoundingBox().intersects(clip)) continue;
                    indices.add(Integer.toString(i));
                    mask |= pieceMask(all.get(i));
                    if (all.get(i) instanceof NetherFortressPieces.CastleCorridorTBalconyPiece)
                        balconyOrientations.add(i + ":" + all.get(i).getOrientation().getName());
                }
                int required = thrones ? 8192 : shapes ? 1024 : turns ? 4096 : balconies ? 2048 : stalkRooms ? 1024 : entrances ? 512 : 256;
                if (crowded) {
                    if (indices.size() <= 8 || indices.size() > 13) throw new AssertionError("not a crowded clip");
                    var result = capture(start, generator, factory, heights, chunk, clip, true);
                    System.out.printf("%d %d %d %d %d %d %s %s %d %s %d %016x %d %d %d %d %d%n",
                        seed, candidate.x, candidate.z, chunk.x, chunk.z, fallback ? 1 : 0,
                        fortressBiome, rejectedBiome, all.size(), String.join(",", indices),
                        result.events(), result.hash(), result.marks(), result.stairs(), result.soulSand(),
                        result.wart(), mask);
                    continue;
                }
                if ((mask & required) == 0 || (mask & 64) != 0 || indices.size() > 8)
                    throw new AssertionError("clip outside supported piece palette");
                if (thrones) {
                    var throne = all.get(11);
                    if (pieceMask(throne) != 8192 || !indices.contains("11"))
                        throw new AssertionError("expected native selected throne");
                    var flag = throne.getClass().getDeclaredField("hasPlacedSpawner");
                    flag.setAccessible(true);
                    if (flag.getBoolean(throne)) throw new AssertionError("unexpected initialized spawner");
                    var prefix = String.format("%d %d %d %d %d %d %s %s %d %s 11:%s",
                        seed, candidate.x, candidate.z, chunk.x, chunk.z, fallback ? 1 : 0,
                        fortressBiome, rejectedBiome, all.size(), String.join(",", indices),
                        throne.getOrientation().getName());
                    try {
                        var result = capture(start, generator, factory, heights, chunk, clip, true);
                        if (row.length != 5 || flag.getBoolean(throne))
                            throw new AssertionError("spawner boundary was not preserved");
                        System.out.printf("%s dry %d %016x %d %d %d %d%n", prefix, result.events(), result.hash(),
                            result.marks(), result.stairs(), result.soulSand(), result.wart());
                    } catch (SpawnerIntent spawner) {
                        if (row.length != 8 || !spawner.pos.equals(new BlockPos(row[5],row[6],row[7])))
                            throw new AssertionError("unexpected native spawner placement", spawner);
                        System.out.printf("%s spawner %d %d %d%n", prefix,
                            spawner.pos.getX(), spawner.pos.getY(), spawner.pos.getZ());
                    }
                } else if (shapes) {
                    var captured = capture(start, generator, factory, heights, chunk, clip, true);
                    if (captured.stairs() == 0 || captured.wart() == 0 || captured.marks() == 0)
                        throw new AssertionError("expected actual typed shape snapshot");
                    var post = shapeChanges(captured, clip);
                    if (post.changes() == 0 || post.stairReads() == 0 || post.seamReads() == 0)
                        throw new AssertionError("expected typed seam observations and shape changes");
                    System.out.printf("%d %d %d %d %d %d %s %s %d %s %d %016x %d %d %d %d %d %d%n",
                        seed, candidate.x, candidate.z, chunk.x, chunk.z, fallback ? 1 : 0,
                        fortressBiome, rejectedBiome, all.size(), String.join(",", indices),
                        post.changes(), post.hash(), captured.marks(), post.stairReads(), post.cropReads(),
                        post.seamReads(), captured.stairs(), captured.wart());
                } else if (turns) {
                    int turnIndex = row[5];
                    boolean pending = row[6] != 0;
                    var turn = all.get(turnIndex);
                    if (pieceMask(turn) != 4096 || !indices.contains(Integer.toString(turnIndex)))
                        throw new AssertionError("expected native selected turn");
                    var flag = turn.getClass().getDeclaredField("isNeedingChest");
                    flag.setAccessible(true);
                    if (flag.getBoolean(turn) != pending) throw new AssertionError("unexpected native pending flag");
                    var prefix = String.format("%d %d %d %d %d %d %s %s %d %s %d:%s:%s:%d",
                        seed, candidate.x, candidate.z, chunk.x, chunk.z, fallback ? 1 : 0,
                        fortressBiome, rejectedBiome, all.size(), String.join(",", indices), turnIndex,
                        turn instanceof NetherFortressPieces.CastleSmallCorridorLeftTurnPiece ? "left" : "right",
                        turn.getOrientation().getName(), pending ? 1 : 0);
                    try {
                        var result = capture(start, generator, factory, heights, chunk, clip, true);
                        if (row.length != 7 || flag.getBoolean(turn) != pending)
                            throw new AssertionError("pending chest boundary was not preserved");
                        System.out.printf("%s dry %d %016x %d %d %d %d%n", prefix, result.events(), result.hash(),
                            result.marks(), result.stairs(), result.soulSand(), result.wart());
                    } catch (ChestIntent chest) {
                        if (row.length != 10 || !chest.pos.equals(new BlockPos(row[7],row[8],row[9])))
                            throw new AssertionError("unexpected native chest placement attempt", chest);
                        System.out.printf("%s pending-in %d %d %d%n", prefix,
                            chest.pos.getX(), chest.pos.getY(), chest.pos.getZ());
                    }
                } else if (balconies) {
                    var result = capture(start, generator, factory, heights, chunk, clip);
                    if (result.marks() == 0) throw new AssertionError("expected visible dry fence marks");
                    System.out.printf("%d %d %d %d %d %d %s %s %d %s %d %016x %d %d %s%n",
                        seed, candidate.x, candidate.z, chunk.x, chunk.z, fallback ? 1 : 0,
                        fortressBiome, rejectedBiome, all.size(), String.join(",", indices),
                        result.events(), result.hash(), result.marks(), result.stairs(),
                        String.join(",", balconyOrientations));
                } else if (stalkRooms) {
                    var result = capture(start, generator, factory, heights, chunk, clip);
                    if (result.soulSand() == 0 || result.wart() == 0)
                        throw new AssertionError("expected visible dry crops");
                    System.out.printf("%d %d %d %d %d %d %s %s %d %s %d %016x %d %d %d %d%n",
                        seed, candidate.x, candidate.z, chunk.x, chunk.z, fallback ? 1 : 0,
                        fortressBiome, rejectedBiome, all.size(), String.join(",", indices),
                        result.events(), result.hash(), result.marks(), result.stairs(), result.soulSand(), result.wart());
                } else if (entrances) {
                    var prefix = String.format("%d %d %d %d %d %d %s %s %d %s",
                        seed, candidate.x, candidate.z, chunk.x, chunk.z, fallback ? 1 : 0,
                        fortressBiome, rejectedBiome, all.size(), String.join(",", indices));
                    try {
                        var result = capture(start, generator, factory, heights, chunk, clip);
                        if (row.length != 5) throw new AssertionError("expected native lava attempt");
                        System.out.printf("%s dry %d %016x %d %d%n", prefix, result.events(),
                            result.hash(), result.marks(), result.stairs());
                    } catch (LavaIntent lava) {
                        if (row.length != 8 || !lava.pos.equals(new BlockPos(row[5],row[6],row[7])))
                            throw new AssertionError("unexpected native lava attempt", lava);
                        System.out.printf("%s lava %d %d %d%n", prefix,
                            lava.pos.getX(), lava.pos.getY(), lava.pos.getZ());
                    }
                } else {
                    var result = capture(start, generator, factory, heights, chunk, clip);
                    if (result.stairs() == 0) throw new AssertionError("expected oriented stair writes");
                    System.out.printf("%d %d %d %d %d %d %s %s %d %s %d %016x %d %d%n",
                        seed, candidate.x, candidate.z, chunk.x, chunk.z, fallback ? 1 : 0,
                        fortressBiome, rejectedBiome, all.size(), String.join(",", indices),
                        result.events(), result.hash(), result.marks(), result.stairs());
                }
            }
        } finally {
            try (var entries = Files.walk(directory)) {
                for (var path : entries.sorted(Comparator.reverseOrder()).toList()) Files.delete(path);
            }
        }
    }

    private static Capture capture(StructureStart start, NoiseBasedChunkGenerator generator,
            PalettedContainerFactory factory, LevelHeightAccessor height, ChunkPos chunk, BoundingBox clip) {
        return capture(start, generator, factory, height, chunk, clip, false);
    }

    private static Capture capture(StructureStart start, NoiseBasedChunkGenerator generator,
            PalettedContainerFactory factory, LevelHeightAccessor height, ChunkPos chunk, BoundingBox clip,
            boolean guardChest) {
        var blocks = new HashMap<BlockPos, BlockState>();
        long[] write = {0, 0xcbf29ce484222325L};
        int[] specialWrites = {0,0,0};
        int[] marks = {0};
        var positionsMarked = new ArrayList<BlockPos>();
        var protoChunk = new ProtoChunk(chunk, UpgradeData.EMPTY, height, factory, null) {
            @Override public void markPosForPostprocessing(BlockPos p) {
                var written = blocks.get(p);
                if (written == null || !written.is(Blocks.NETHER_BRICK_FENCE)) throw new AssertionError(p);
                event(write, p, 32);
                marks[0]++;
                positionsMarked.add(p.immutable());
            }
        };
        var level = (WorldGenLevel) Proxy.newProxyInstance(WorldGenLevel.class.getClassLoader(),
            new Class<?>[]{WorldGenLevel.class}, (p,m,a) -> switch (m.getName()) {
                case "getMinY" -> 0;
                case "getFluidState" -> Fluids.EMPTY.defaultFluidState();
                case "getChunk" -> protoChunk;
                case "getBlockState" -> {
                    var at = (BlockPos)a[0];
                    if (guardChest && StackWalker.getInstance(StackWalker.Option.RETAIN_CLASS_REFERENCE).walk(frames -> frames.anyMatch(frame ->
                            frame.getMethodName().equals("createChest") && frame.getDeclaringClass() == StructurePiece.class)))
                        throw new ChestIntent(at);
                    var placed = blocks.get(at);
                    yield placed != null ? placed : at.getY() <= 32
                        ? Blocks.NETHERRACK.defaultBlockState() : Blocks.AIR.defaultBlockState();
                }
                case "setBlock" -> {
                    var pos = (BlockPos)a[0];
                    var state = (BlockState)a[1];
                    if (!clip.isInside(pos) || !a[2].equals(2)) throw new AssertionError(pos);
                    if (state.is(Blocks.LAVA)) throw new LavaIntent(pos);
                    if (state.is(Blocks.SPAWNER)) throw new SpawnerIntent(pos);
                    blocks.put(pos.immutable(), state);
                    int block = kind(state);
                    if (block == 44) specialWrites[1]++;
                    else if (block == 45) specialWrites[2]++;
                    else if (block >= 40) specialWrites[0]++;
                    event(write, pos, block);
                    yield true;
                }
                default -> throw new AssertionError(m);
            });
        var placementRandom = new LegacyRandomSource(42);
        start.placeInChunk(level,null,generator,placementRandom,clip,chunk);
        if (placementRandom.nextInt() != new LegacyRandomSource(42).nextInt())
            throw new AssertionError("placement RNG changed");
        return new Capture(write[0], write[1], marks[0], specialWrites[0], specialWrites[1], specialWrites[2],
            blocks, positionsMarked);
    }

    private static ShapeCapture shapeChanges(Capture captured, BoundingBox clip) throws Exception {
        var bind = Holder.Reference.class.getDeclaredMethod("bindTags", Collection.class);
        bind.setAccessible(true);
        var holder = Blocks.NETHER_BRICK_FENCE.builtInRegistryHolder();
        var tags = new ArrayList<>(holder.tags().toList());
        if (!tags.contains(BlockTags.FENCES)) tags.add(BlockTags.FENCES);
        bind.invoke(holder, tags);
        if (!Blocks.NETHER_BRICK_FENCE.defaultBlockState().is(BlockTags.FENCES)
                || Blocks.NETHER_BRICK_FENCE.defaultBlockState().is(BlockTags.WOODEN_FENCES))
            throw new AssertionError("incorrect owned tag binding");

        // Explicit dry snapshot only. There are no native shape writes or
        // notifications: apply results to the private read map, then hash.
        var blocks = new HashMap<>(captured.blocks());
        var marks = new ArrayList<>(captured.positionsMarked());
        marks.sort(Comparator.comparingInt(pos -> Math.floorDiv(pos.getY(), 16)));
        long[] result = {0, 0xcbf29ce484222325L};
        int[] seen = {0,0,0};
        var random = new LegacyRandomSource(43);
        var level = (LevelAccessor) Proxy.newProxyInstance(LevelAccessor.class.getClassLoader(),
            new Class<?>[]{LevelAccessor.class}, (p,m,a) -> switch (m.getName()) {
                case "getRandom" -> random;
                case "getBlockState" -> {
                    var pos = (BlockPos)a[0];
                    if (!clip.isInside(pos)) seen[2]++;
                    var dry = blocks.get(pos);
                    if (dry == null) yield pos.getY() > 32 ? Blocks.AIR.defaultBlockState()
                        : Blocks.NETHER_BRICKS.defaultBlockState();
                    int kind = kind(dry);
                    if (kind >= 40 && kind < 44) seen[0]++;
                    if (kind >= 44) seen[1]++;
                    yield dry;
                }
                default -> throw new AssertionError(m);
            });
        for (var pos : marks) {
            var before = blocks.get(pos);
            if (before == null) throw new AssertionError("no prior mark state");
            if (before.is(Blocks.AIR) || before.is(Blocks.NETHER_BRICKS)) continue;
            if (!before.is(Blocks.NETHER_BRICK_FENCE)) throw new AssertionError("unmodeled overwritten mark");
            var after = Block.updateFromNeighbourShapes(before, level, pos);
            if (after != before) {
                blocks.put(pos, after);
                int oldBits = kind(before) - 16;
                int newBits = kind(after) - 16;
                result[0]++;
                for (int word : new int[]{pos.getX(),pos.getY(),pos.getZ(),oldBits,newBits})
                    result[1] = (result[1] ^ Integer.toUnsignedLong(word))*0x100000001b3L;
            }
        }
        if (random.nextInt() != new LegacyRandomSource(43).nextInt())
            throw new AssertionError("fence shape pass consumed RNG");
        return new ShapeCapture(result[0], result[1], seen[0], seen[1], seen[2]);
    }

    private static int pieceMask(StructurePiece p) {
        if (p instanceof NetherFortressPieces.BridgeCrossing) return 1;
        if (p instanceof NetherFortressPieces.BridgeStraight) return 2;
        if (p instanceof NetherFortressPieces.RoomCrossing) return 4;
        if (p instanceof NetherFortressPieces.BridgeEndFiller) return 8;
        if (p instanceof NetherFortressPieces.CastleSmallCorridorPiece) return 16;
        if (p instanceof NetherFortressPieces.CastleSmallCorridorCrossingPiece) return 32;
        if (p instanceof NetherFortressPieces.StairsRoom) return 128;
        if (p instanceof NetherFortressPieces.CastleCorridorStairsPiece) return 256;
        if (p instanceof NetherFortressPieces.CastleEntrance) return 512;
        if (p instanceof NetherFortressPieces.CastleStalkRoom) return 1024;
        if (p instanceof NetherFortressPieces.CastleCorridorTBalconyPiece) return 2048;
        if (p instanceof NetherFortressPieces.CastleSmallCorridorLeftTurnPiece
            || p instanceof NetherFortressPieces.CastleSmallCorridorRightTurnPiece) return 4096;
        if (p instanceof NetherFortressPieces.MonsterThrone) return 8192;
        return 64;
    }
}
