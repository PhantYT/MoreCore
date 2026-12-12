// Offline Java 1.21.11 reference: run with the mapped server classpath and the fixture path.
// The quart map and rock runs are controlled fixture input, not a naturally generated world.
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.levelgen.DensityFunctions;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.NoiseChunk;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.blending.Blender;
class WorldgenNetherMixedDryProbe {
 public static void main(String[] args) throws Exception {
   var out=System.out;
   SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
   try {
   var reg=VanillaRegistries.createLookup();
   var settings=reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER).value();
   var presetKey=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.withDefaultNamespace("nether"));
   var biome=net.minecraft.world.level.biome.MultiNoiseBiomeSource.createFromPreset(reg.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(presetKey));
   var heights=net.minecraft.world.level.LevelHeightAccessor.create(0,128);
   var generator=new net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator(biome,reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
   var r=new net.minecraft.core.MappedRegistry<net.minecraft.world.level.biome.Biome>(Registries.BIOME,com.mojang.serialization.Lifecycle.stable());
   reg.lookupOrThrow(Registries.BIOME).listElements().forEach(b->r.register(b.key(),b.value(),net.minecraft.core.RegistrationInfo.BUILT_IN));
   var registryAccess=new net.minecraft.core.RegistryAccess.ImmutableRegistryAccess(java.util.List.of(r.freeze()));
   var factory=net.minecraft.world.level.chunk.PalettedContainerFactory.create(registryAccess);
   var context=new net.minecraft.world.level.levelgen.WorldGenerationContext(generator,heights);


   var holders = java.util.List.of(
       r.getOrThrow(net.minecraft.world.level.biome.Biomes.NETHER_WASTES),
       r.getOrThrow(net.minecraft.world.level.biome.Biomes.CRIMSON_FOREST),
       r.getOrThrow(net.minecraft.world.level.biome.Biomes.WARPED_FOREST));
   var materials = java.util.List.of(
       Blocks.AIR.defaultBlockState(), settings.defaultBlock(), Blocks.SOUL_SAND.defaultBlockState(),
       Blocks.GRAVEL.defaultBlockState(), settings.defaultFluid(), Blocks.CRIMSON_NYLIUM.defaultBlockState(),
       Blocks.WARPED_NYLIUM.defaultBlockState(), Blocks.NETHER_WART_BLOCK.defaultBlockState(),
       Blocks.WARPED_WART_BLOCK.defaultBlockState());
   var marker = (DensityFunctions.BeardifierOrMarker) Class.forName(
       "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
   int measured = 0, accepted = 0, mixed = 0;
   for (var line : java.nio.file.Files.readAllLines(java.nio.file.Path.of(args[0]))) {
     var f = line.strip().split("\\s+");
     if (f.length != 18) throw new AssertionError("malformed fixture: " + line);
     long seed = Long.parseLong(f[0]);
     int cx = Integer.parseInt(f[1]), cz = Integer.parseInt(f[2]);
     long zoom = net.minecraft.world.level.biome.BiomeManager.obfuscateSeed(seed);
     if (zoom != Long.parseUnsignedLong(f[3], 16)) throw new AssertionError("unexpected zoom seed");
     var manager = new net.minecraft.world.level.biome.BiomeManager(
         (qx, qy, qz) -> holders.get(Math.floorMod(qx + qz + (qy >= 5 ? 1 : 0), 3)), zoom);
     var state = RandomState.create(reg, NoiseGeneratorSettings.NETHER, seed);
     var pos = new net.minecraft.world.level.ChunkPos(cx, cz);
     var chunk = new net.minecraft.world.level.chunk.ProtoChunk(
         pos, net.minecraft.world.level.chunk.UpgradeData.EMPTY, heights, factory, null);
     var biomes = new int[16][16][36];
     int[] counts = new int[12];
     for (int dz = 0; dz < 16; ++dz) for (int dx = 0; dx < 16; ++dx) {
       int top = 28 + dx % 7;
       int x = pos.getMinBlockX() + dx, z = pos.getMinBlockZ() + dz;
       int[] column = biomes[dz][dx];
       for (int y = 11; y <= 35; ++y) {
         column[y] = holders.indexOf(manager.getBiome(new net.minecraft.core.BlockPos(x, y, z)));
         if (column[y] < 0) throw new AssertionError("unexpected biome");
       }
       boolean keep = true;
       for (int y = 12; y <= 18; ++y) keep &= column[y] == column[12];
       for (int y = 24; y <= top; ++y) keep &= column[y] == column[24];
       if (!keep) continue;
       counts[0]++;
       if (column[12] != column[24]) counts[1]++;
       for (int y = 12; y <= 18; ++y) chunk.setBlockState(new net.minecraft.core.BlockPos(x, y, z), settings.defaultBlock());
       for (int y = 24; y <= top; ++y) chunk.setBlockState(new net.minecraft.core.BlockPos(x, y, z), settings.defaultBlock());
     }
     var noiseChunk = new NoiseChunk(4, state, pos.getMinBlockX(), pos.getMinBlockZ(),
         settings.noiseSettings(), marker, settings, (x, y, z) -> new Aquifer.FluidStatus(32, settings.defaultFluid()),
         Blender.empty());
     state.surfaceSystem().buildSurface(state, manager, r, false, context, chunk, noiseChunk, settings.surfaceRule());
     long biomeHash = 0xcbf29ce484222325L, materialHash = biomeHash;
     for (int dz = 0; dz < 16; ++dz) for (int dx = 0; dx < 16; ++dx) for (int y = 11; y <= 35; ++y) {
       int b = biomes[dz][dx][y];
       var actual = chunk.getBlockState(new net.minecraft.core.BlockPos(pos.getMinBlockX() + dx, y, pos.getMinBlockZ() + dz));
       int m = materials.indexOf(actual);
       if (m < 0) throw new AssertionError("unknown fixture material " + actual);
       biomeHash = (biomeHash ^ b) * 0x100000001b3L;
       materialHash = (materialHash ^ m) * 0x100000001b3L;
       if (m != 0) counts[2 + b]++;
       if (m >= 2) counts[3 + m]++;
       measured++;
     }
     if (biomeHash != Long.parseUnsignedLong(f[4], 16) || materialHash != Long.parseUnsignedLong(f[5], 16)) {
       throw new AssertionError("digest mismatch: " + line);
     }
     for (int i = 0; i < counts.length; ++i) {
       if (counts[i] != Integer.parseInt(f[6 + i])) throw new AssertionError("count mismatch: " + line);
     }
     accepted += counts[0];
     mixed += counts[1];
   }
   if (measured != 32000 || accepted != 159 || mixed != 158) throw new AssertionError("unexpected coverage");
   out.printf("Mixed Nether dry surface: %d cells, %d admitted columns, %d mixed columns%n", measured, accepted, mixed);
   } catch (Throwable t) { t.printStackTrace(out); throw t; }
 }
}
