// Offline Java 1.21.11 reference: run with the mapped server classpath.
// Writes public Java SurfaceSystem results for fixed, owned lava-over-rock columns.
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
class WorldgenNetherRoofLavaProbe {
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

   var biomeHolder = r.getOrThrow(net.minecraft.world.level.biome.Biomes.NETHER_WASTES);
   var marker = (DensityFunctions.BeardifierOrMarker) Class.forName(
       "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
   long[][] samples = {{0,-2048,-2048},{0,-2009,-2048},{0,-1978,-2048},{0,1184,-2005},
       {0,-1891,-2048},{-1,-959,-2048},{-1,-1991,-2048}};
   for (var sample : samples) {
     long seed = sample[0];
     int x = (int) sample[1], z = (int) sample[2];
     var state=RandomState.create(reg, NoiseGeneratorSettings.NETHER, seed);
     int depth = new DepthReference(state, settings, new LegacyRandomSource(seed).forkPositional()).depth(x, z);
     var a = state.getOrCreateNoise(net.minecraft.world.level.levelgen.Noises.SOUL_SAND_LAYER).getValue(x, 0, z);
     var b = state.getOrCreateNoise(net.minecraft.world.level.levelgen.Noises.GRAVEL_LAYER).getValue(x, 0, z);
     var pos = new net.minecraft.world.level.ChunkPos(Math.floorDiv(x, 16), Math.floorDiv(z, 16));
     var manager = new net.minecraft.world.level.biome.BiomeManager(
         (qx,qy,qz)->biomeHolder, net.minecraft.world.level.biome.BiomeManager.obfuscateSeed(seed));
     for (int top : new int[]{16, 24, 30}) for (int roof : new int[]{36,40,44,48,52,56,60,64,68,72,76,80,84,88,92,96,100,104,108,112,116,120,122}) {
       int fill = 31;
       var chunk = new net.minecraft.world.level.chunk.ProtoChunk(
           pos, net.minecraft.world.level.chunk.UpgradeData.EMPTY, heights, factory, null);
       for (int y=0; y<=top; ++y) chunk.setBlockState(new net.minecraft.core.BlockPos(x,y,z), settings.defaultBlock());
       for (int y=top+1; y<=fill; ++y) chunk.setBlockState(new net.minecraft.core.BlockPos(x,y,z),settings.defaultFluid());
       for (int y=roof; y<128; ++y) chunk.setBlockState(new net.minecraft.core.BlockPos(x,y,z), settings.defaultBlock());
       var noiseChunk = new NoiseChunk(4,state,pos.getMinBlockX(),pos.getMinBlockZ(),settings.noiseSettings(),
           marker,settings,(qx,qy,qz)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
       state.surfaceSystem().buildSurface(state, manager, r, false, context, chunk, noiseChunk, settings.surfaceRule());
       StringBuilder cells = new StringBuilder();
       for (int y=0; y<128; ++y) {
         var s = chunk.getBlockState(new net.minecraft.core.BlockPos(x,y,z));
         cells.append(s == settings.defaultBlock() ? 'n' : s == settings.defaultFluid() ? 'l' :
             s.is(Blocks.BEDROCK) ? 'b' : s.is(Blocks.SOUL_SAND) ? 's' : s.is(Blocks.GRAVEL) ? 'g' : s.isAir() ? 'a' : '?');
       }
       out.printf("%d %d %d %d %016x %016x %d %d %d %s%n",seed,x,z,depth,
          Double.doubleToRawLongBits(a), Double.doubleToRawLongBits(b), top, fill, roof, cells);
     }
   }
 } catch (Throwable t) { t.printStackTrace(out); throw t; }
 }
 static class DepthReference extends net.minecraft.world.level.levelgen.SurfaceSystem{
   DepthReference(RandomState s,NoiseGeneratorSettings settings,net.minecraft.world.level.levelgen.PositionalRandomFactory r){super(s,settings.defaultBlock(),settings.seaLevel(),r);}
   int depth(int x,int z){return getSurfaceDepth(x,z);}
 }
}
