// Offline Java 1.21.11 reference: run with the mapped server classpath.
// Native noise, seeded biome selection and surface for known naturally uniform Crimson and Warped Forest chunks.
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
class WorldgenNetherUniformForestChunkProbe {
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

   var holder = r.getOrThrow(net.minecraft.world.level.biome.Biomes.NETHER_WASTES);
   var marker = (DensityFunctions.BeardifierOrMarker) Class.forName(
       "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
   long[][] samples = {{0,-32,-12,0},{-1,-32,-32,0},{0,31,7,1},{-1,-32,-4,1}};
   for (var sample:samples) {
     long seed=sample[0];
     var expected=sample[3]==0?net.minecraft.world.level.biome.Biomes.CRIMSON_FOREST:net.minecraft.world.level.biome.Biomes.WARPED_FOREST;
     var pos=new net.minecraft.world.level.ChunkPos((int)sample[1],(int)sample[2]);
     var state=RandomState.create(reg,NoiseGeneratorSettings.NETHER,seed);
     var manager=new net.minecraft.world.level.biome.BiomeManager(
         (qx,qy,qz)->biome.getNoiseBiome(qx,qy,qz,state.sampler()), net.minecraft.world.level.biome.BiomeManager.obfuscateSeed(seed));
     var chunk=new net.minecraft.world.level.chunk.ProtoChunk(
         pos,net.minecraft.world.level.chunk.UpgradeData.EMPTY,heights,factory,null);
     for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
       int wx=pos.getMinBlockX()+x,wz=pos.getMinBlockZ()+z;
       var col=generator.getBaseColumn(wx,wz,heights,state);
       for(int y=0;y<128;y++) {
         var at=new net.minecraft.core.BlockPos(wx,y,wz);
         if(!manager.getBiome(at).is(expected)) throw new AssertionError("not uniform Wastes");
         chunk.setBlockState(at,col.getBlock(y));
       }
     }
     chunk.fillBiomesFromNoise(biome,state.sampler());
     var noiseChunk=new NoiseChunk(4,state,pos.getMinBlockX(),pos.getMinBlockZ(),settings.noiseSettings(),
         marker,settings,(a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
     state.surfaceSystem().buildSurface(state,manager,r,false,context,chunk,noiseChunk,settings.surfaceRule());
     var maps=java.util.List.of(
         new net.minecraft.world.level.levelgen.Heightmap(chunk,net.minecraft.world.level.levelgen.Heightmap.Types.WORLD_SURFACE),
         new net.minecraft.world.level.levelgen.Heightmap(chunk,net.minecraft.world.level.levelgen.Heightmap.Types.OCEAN_FLOOR),
         new net.minecraft.world.level.levelgen.Heightmap(chunk,net.minecraft.world.level.levelgen.Heightmap.Types.MOTION_BLOCKING));
     long blockHash=0xcbf29ce484222325L,heightHash=blockHash;
     int[] counts = new int[8];
     for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
       for(int y=0;y<128;y++) {
         var actual=chunk.getBlockState(new net.minecraft.core.BlockPos(pos.getMinBlockX()+x,y,pos.getMinBlockZ()+z));
         int m="anlbcwkv".indexOf(code(settings,actual));
         if(m<0) throw new AssertionError("unknown material");
         blockHash=(blockHash^m)*0x100000001b3L;
         counts[m]++;
         for(var map:maps) map.update(x,y,z,actual);
       }
       for(var map:maps) heightHash=(heightHash^map.getFirstAvailable(x,z))*0x100000001b3L;
     }
     for(int y=0;y<32;y++) for(int z=0;z<4;z++) for(int x=0;x<4;x++) {
       if(!chunk.getSection(y/4).getNoiseBiome(x,y%4,z).is(expected))
         throw new AssertionError("unexpected palette");
     }
     out.printf("%d %d %d %d %016x %016x",seed,sample[1],sample[2],sample[3],blockHash,heightHash);
     for(int count:counts) out.printf(" %d",count);
     out.println();
   }
 } catch (Throwable t) { t.printStackTrace(out); throw t; }
 }
 static char code(NoiseGeneratorSettings s,net.minecraft.world.level.block.state.BlockState b) {
   return b==s.defaultBlock()?'n':b==s.defaultFluid()?'l':b.isAir()?'a':b.is(Blocks.BEDROCK)?'b':b.is(Blocks.CRIMSON_NYLIUM)?'c':b.is(Blocks.WARPED_NYLIUM)?'w':b.is(Blocks.NETHER_WART_BLOCK)?'k':b.is(Blocks.WARPED_WART_BLOCK)?'v':'?';
 }
 static class DepthReference extends net.minecraft.world.level.levelgen.SurfaceSystem{
   DepthReference(RandomState s,NoiseGeneratorSettings settings,net.minecraft.world.level.levelgen.PositionalRandomFactory r){super(s,settings.defaultBlock(),settings.seaLevel(),r);}
   int depth(int x,int z){return getSurfaceDepth(x,z);}
 }

}
