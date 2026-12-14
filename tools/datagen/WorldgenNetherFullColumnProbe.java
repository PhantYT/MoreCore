// Offline Java 1.21.11 reference: run with the mapped server classpath.
// Writes public Java SurfaceSystem results for fully solid netherrack columns.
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
class WorldgenNetherFullColumnProbe {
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

   var marker = (DensityFunctions.BeardifierOrMarker) Class.forName(
       "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
   long[][] samples = {{0,-2048,-2048},{0,-2009,-2048},{-1,-959,-2048},{-1,-1991,-2048},{-123456789012345L,-48,48}};
   var keys = java.util.List.of(net.minecraft.world.level.biome.Biomes.NETHER_WASTES,
       net.minecraft.world.level.biome.Biomes.SOUL_SAND_VALLEY, net.minecraft.world.level.biome.Biomes.CRIMSON_FOREST,
       net.minecraft.world.level.biome.Biomes.WARPED_FOREST, net.minecraft.world.level.biome.Biomes.BASALT_DELTAS);
   for (var sample : samples) {
     long seed = sample[0];
     int x = (int) sample[1], z = (int) sample[2];
     var state=RandomState.create(reg, NoiseGeneratorSettings.NETHER, seed);
     var pos = new net.minecraft.world.level.ChunkPos(Math.floorDiv(x, 16), Math.floorDiv(z, 16));
     for (var key: keys) {
       var holder=r.getOrThrow(key);
       var manager = new net.minecraft.world.level.biome.BiomeManager(
           (qx,qy,qz)->holder, net.minecraft.world.level.biome.BiomeManager.obfuscateSeed(seed));
       var chunk = new net.minecraft.world.level.chunk.ProtoChunk(
           pos, net.minecraft.world.level.chunk.UpgradeData.EMPTY, heights, factory, null);
       for (int y=0; y<128; ++y) chunk.setBlockState(new net.minecraft.core.BlockPos(x,y,z), settings.defaultBlock());
       var noiseChunk = new NoiseChunk(4,state,pos.getMinBlockX(),pos.getMinBlockZ(),settings.noiseSettings(),
           marker,settings,(qx,qy,qz)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
       state.surfaceSystem().buildSurface(state, manager, r, false, context, chunk, noiseChunk, settings.surfaceRule());
       StringBuilder cells = new StringBuilder();
       for (int y=0; y<128; ++y) {
         var s = chunk.getBlockState(new net.minecraft.core.BlockPos(x,y,z));
         cells.append(s == settings.defaultBlock() ? 'n' : s.is(Blocks.BEDROCK) ? 'b' : '?');
       }
       out.printf("%d %d %d %s %s%n",seed,x,z,key.identifier(),cells);
     }
   }
 } catch (Throwable t) { t.printStackTrace(out); throw t; }
 }
 static class DepthReference extends net.minecraft.world.level.levelgen.SurfaceSystem{
   DepthReference(RandomState s,NoiseGeneratorSettings settings,net.minecraft.world.level.levelgen.PositionalRandomFactory r){super(s,settings.defaultBlock(),settings.seaLevel(),r);}
   int depth(int x,int z){return getSurfaceDepth(x,z);}
 }
}
