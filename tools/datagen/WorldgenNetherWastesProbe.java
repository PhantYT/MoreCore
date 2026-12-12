// Offline Java 1.21.11 reference: run with the mapped server classpath.
// Pass the compact fixture path to assert all observed cells and exact named-noise bits.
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
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.NoiseChunk;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.blending.Blender;
class WorldgenNetherWastesProbe {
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

   int[] tops = {28, 29, 30, 31, 32, 33, 34, -32};
   int profiles = 0, cells = 0;
   var biomeHolder = r.getOrThrow(net.minecraft.world.level.biome.Biomes.NETHER_WASTES);
   var marker = (DensityFunctions.BeardifierOrMarker) Class.forName(
       "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
   for (var line : java.nio.file.Files.readAllLines(java.nio.file.Path.of(args[0]))) {
     var fields = line.strip().split("\\s+");
     if (fields.length != 14) throw new AssertionError("malformed fixture: " + line);
     long seed = Long.parseLong(fields[0]);
     int x = Integer.parseInt(fields[1]), z = Integer.parseInt(fields[2]);
     var state = RandomState.create(reg, NoiseGeneratorSettings.NETHER, seed);
     int depth = new DepthReference(state, settings, new LegacyRandomSource(seed).forkPositional()).depth(x, z);
     var a = state.getOrCreateNoise(net.minecraft.world.level.levelgen.Noises.SOUL_SAND_LAYER).getValue(x, 0, z);
     var b = state.getOrCreateNoise(net.minecraft.world.level.levelgen.Noises.GRAVEL_LAYER).getValue(x, 0, z);
     if (depth != Integer.parseInt(fields[3]) ||
         Double.doubleToRawLongBits(a) != Long.parseUnsignedLong(fields[4], 16) ||
         Double.doubleToRawLongBits(b) != Long.parseUnsignedLong(fields[5], 16)) {
       throw new AssertionError("depth/noise mismatch: " + line);
     }
     var pos = new net.minecraft.world.level.ChunkPos(Math.floorDiv(x, 16), Math.floorDiv(z, 16));
     var manager = new net.minecraft.world.level.biome.BiomeManager(
         (qx, qy, qz) -> biomeHolder, net.minecraft.world.level.biome.BiomeManager.obfuscateSeed(seed));
     for (int i = 0; i < tops.length; i++) {
       int top = Math.abs(tops[i]);
       var chunk = new net.minecraft.world.level.chunk.ProtoChunk(
           pos, net.minecraft.world.level.chunk.UpgradeData.EMPTY, heights, factory, null);
       for (int y = 12; y <= 18; y++) chunk.setBlockState(new net.minecraft.core.BlockPos(x, y, z), settings.defaultBlock());
       for (int y = 24; y <= top; y++) chunk.setBlockState(new net.minecraft.core.BlockPos(x, y, z), settings.defaultBlock());
       if (tops[i] < 0) chunk.setBlockState(new net.minecraft.core.BlockPos(x, top, z), Blocks.BLACKSTONE.defaultBlockState());
       var noiseChunk = new NoiseChunk(4, state, pos.getMinBlockX(), pos.getMinBlockZ(),
           settings.noiseSettings(), marker, settings, (qx, qy, qz) -> new Aquifer.FluidStatus(32, Blocks.LAVA.defaultBlockState()),
           Blender.empty());
       state.surfaceSystem().buildSurface(state, manager, r, false, context, chunk, noiseChunk, settings.surfaceRule());
       String cap = fields[i + 6];
       for (int y = 11; y <= top + 1; y++) {
         char code = (y >= 12 && y <= 18 || y >= 24 && y <= top) ? 'n' : 'a';
         if (y == 18 && depth == 0) code = 'l';
         if (!cap.equals("-") && y <= top && y > top - cap.length()) {
           code = cap.charAt(y - (top + 1 - cap.length()));
         }
         var expected = switch (code) {
           case 'a' -> Blocks.AIR.defaultBlockState();
           case 'n' -> settings.defaultBlock();
           case 's' -> Blocks.SOUL_SAND.defaultBlockState();
           case 'g' -> Blocks.GRAVEL.defaultBlockState();
           case 'l' -> settings.defaultFluid();
           case 'b' -> Blocks.BLACKSTONE.defaultBlockState();
           default -> throw new AssertionError("unknown fixture block " + code);
         };
         var got = chunk.getBlockState(new net.minecraft.core.BlockPos(x, y, z));
         if (got != expected) throw new AssertionError(seed + " " + x + " " + y + " " + z + " top " + tops[i]
             + " got " + got + " expected " + expected);
         cells++;
       }
       profiles++;
     }
   }
   if (profiles != 56 || cells != 1239) throw new AssertionError("unexpected fixture counts");
   out.println("Nether Wastes: " + profiles + " profiles, " + cells + " cells");
   } catch (Throwable t) { t.printStackTrace(out); throw t; }
 }
 static class DepthReference extends net.minecraft.world.level.levelgen.SurfaceSystem{
   DepthReference(RandomState s,NoiseGeneratorSettings settings,net.minecraft.world.level.levelgen.PositionalRandomFactory r){super(s,settings.defaultBlock(),settings.seaLevel(),r);}
   int depth(int x,int z){return getSurfaceDepth(x,z);}
 }
}
