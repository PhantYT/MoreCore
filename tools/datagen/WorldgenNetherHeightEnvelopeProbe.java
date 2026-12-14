// Offline Java 1.21.11 reference: run with the mapped server classpath.
// Native surface, upper air and quart biomes using the Nether dimension’s full 256-block envelope.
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
class WorldgenNetherHeightEnvelopeProbe {
 public static void main(String[] args) throws Exception {
   var out=System.out;
   SharedConstants.tryDetectVersion(); Bootstrap.bootStrap();
   try {
   var reg=VanillaRegistries.createLookup();
   var settings=reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER).value();
   var presetKey=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.withDefaultNamespace("nether"));
   var biome=net.minecraft.world.level.biome.MultiNoiseBiomeSource.createFromPreset(reg.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(presetKey));
   var heights=net.minecraft.world.level.LevelHeightAccessor.create(0,256);
   var generator=new net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator(biome,reg.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(NoiseGeneratorSettings.NETHER));
   var r=new net.minecraft.core.MappedRegistry<net.minecraft.world.level.biome.Biome>(Registries.BIOME,com.mojang.serialization.Lifecycle.stable());
   reg.lookupOrThrow(Registries.BIOME).listElements().forEach(b->r.register(b.key(),b.value(),net.minecraft.core.RegistrationInfo.BUILT_IN));
   var registryAccess=new net.minecraft.core.RegistryAccess.ImmutableRegistryAccess(java.util.List.of(r.freeze()));
   var factory=net.minecraft.world.level.chunk.PalettedContainerFactory.create(registryAccess);
   var context=new net.minecraft.world.level.levelgen.WorldGenerationContext(generator,heights);

   var holder = r.getOrThrow(net.minecraft.world.level.biome.Biomes.NETHER_WASTES);
   var marker = (DensityFunctions.BeardifierOrMarker) Class.forName(
       "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
   var samples = new java.util.ArrayList<long[]>();
   for (long seed:new long[]{0,-1,12345,-123456789012345L})
     for (long[] row:new long[][]{{seed,0,0},{seed,-2,1},{seed,3,-3},{seed,-17,18}}) samples.add(row);
   samples.addAll(java.util.List.of(
       new long[]{0,0,-16},new long[]{-1,-1,-16},new long[]{-123456789012345L,1,-16},new long[]{12345,-3,3}));
   for (long[] sample:samples) {
     long seed=sample[0];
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
         if(biomeId(manager.getBiome(at))<0) throw new AssertionError("unsupported biome");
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
     int[] counts = new int[13];
     for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
       for(int y=0;y<256;y++) {
         var actual=chunk.getBlockState(new net.minecraft.core.BlockPos(pos.getMinBlockX()+x,y,pos.getMinBlockZ()+z));
         int m="anlbsgcwkvtxo".indexOf(code(settings,actual));
         if(m<0 || (y>=128 && m!=0)) throw new AssertionError("unexpected envelope material");
         blockHash=(blockHash^m)*0x100000001b3L;
         counts[m]++;
         for(var map:maps) map.update(x,y,z,actual);
       }
       for(var map:maps) heightHash=(heightHash^map.getFirstAvailable(x,z))*0x100000001b3L;
     }
     long quartHash=0xcbf29ce484222325L;
     int mask=0;
     for(int y=0;y<64;y++) for(int z=0;z<4;z++) for(int x=0;x<4;x++) {
       int id=biomeId(chunk.getSection(y/4).getNoiseBiome(x,y%4,z));
       if(id<0 || id!=biomeId(chunk.getSection(0).getNoiseBiome(x,0,z))) throw new AssertionError("nonvertical palette");
       mask|=1<<id;
       quartHash=(quartHash^id)*0x100000001b3L;
     }
     if(mask==0)throw new AssertionError("empty palette");
     out.printf("%d %d %d %016x %016x %016x",seed,sample[1],sample[2],blockHash,heightHash,quartHash);
     for(int count:counts) out.printf(" %d",count);
     out.println();
   }
 } catch (Throwable t) { t.printStackTrace(out); throw t; }
 }
 static int biomeId(net.minecraft.core.Holder<net.minecraft.world.level.biome.Biome> b) {
   var keys=net.minecraft.world.level.biome.Biomes.NETHER_WASTES;
   if(b.is(keys))return 0;
   if(b.is(net.minecraft.world.level.biome.Biomes.CRIMSON_FOREST))return 1;
   if(b.is(net.minecraft.world.level.biome.Biomes.WARPED_FOREST))return 2;
   if(b.is(net.minecraft.world.level.biome.Biomes.BASALT_DELTAS))return 3;
   if(b.is(net.minecraft.world.level.biome.Biomes.SOUL_SAND_VALLEY))return 4;
   return -1;
 }
 static char code(NoiseGeneratorSettings s,net.minecraft.world.level.block.state.BlockState b) {
   return b==s.defaultBlock()?'n':b==s.defaultFluid()?'l':b.isAir()?'a':b.is(Blocks.BEDROCK)?'b':b.is(Blocks.SOUL_SAND)?'s':b.is(Blocks.GRAVEL)?'g':b.is(Blocks.CRIMSON_NYLIUM)?'c':b.is(Blocks.WARPED_NYLIUM)?'w':b.is(Blocks.NETHER_WART_BLOCK)?'k':b.is(Blocks.WARPED_WART_BLOCK)?'v':b.is(Blocks.BASALT)?'t':b.is(Blocks.BLACKSTONE)?'x':b.is(Blocks.SOUL_SOIL)?'o':'?';
 }
 static class DepthReference extends net.minecraft.world.level.levelgen.SurfaceSystem{
   DepthReference(RandomState s,NoiseGeneratorSettings settings,net.minecraft.world.level.levelgen.PositionalRandomFactory r){super(s,settings.defaultBlock(),settings.seaLevel(),r);}
   int depth(int x,int z){return getSurfaceDepth(x,z);}
 }

}
