// Offline Java 1.21.11 reference: run with the mapped server classpath, then keep the forest rows.
// The two kind-1 rows amplify only NETHER_WART as a branch discriminator, not seed parity.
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
class WorldgenNetherForestProbe {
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
   long seed=0;
   var ordinary=RandomState.create(reg,NoiseGeneratorSettings.NETHER,seed);
   var wartKey=net.minecraft.world.level.levelgen.Noises.NETHER_WART;
   var original=reg.lookupOrThrow(Registries.NOISE);
   var replacement=new net.minecraft.core.MappedRegistry<net.minecraft.world.level.levelgen.synth.NormalNoise.NoiseParameters>(Registries.NOISE,com.mojang.serialization.Lifecycle.stable());
   var bumped=new net.minecraft.world.level.levelgen.synth.NormalNoise.NoiseParameters(-3,4.0,0.0,0.0,3.6);
   var bump=replacement.register(wartKey,bumped,net.minecraft.core.RegistrationInfo.BUILT_IN);replacement.freeze();
   var patched=new net.minecraft.core.HolderGetter<net.minecraft.world.level.levelgen.synth.NormalNoise.NoiseParameters>(){
      public java.util.Optional<net.minecraft.core.Holder.Reference<net.minecraft.world.level.levelgen.synth.NormalNoise.NoiseParameters>> get(ResourceKey<net.minecraft.world.level.levelgen.synth.NormalNoise.NoiseParameters> k){return k.equals(wartKey)?java.util.Optional.of(bump):original.get(k);}
      public java.util.Optional<net.minecraft.core.HolderSet.Named<net.minecraft.world.level.levelgen.synth.NormalNoise.NoiseParameters>> get(net.minecraft.tags.TagKey<net.minecraft.world.level.levelgen.synth.NormalNoise.NoiseParameters> k){return original.get(k);}
   };
   var boosted=RandomState.create(settings,patched,seed);
   for(boolean warped:new boolean[]{false,true})for(int[] p:new int[][]{
      {-2048,-2048,30,0},{-2048,-2048,31,0},{-2048,-2048,32,0},{-2044,-2048,32,0},
      {-2008,-2048,30,0},{-2008,-2048,31,0},{-2008,-2048,32,0},{-2048,-2048,32,1},{-2048,-2048,33,2}
   }) {
     int x=p[0],z=p[1],top=p[2];
     var state=p[3]==1?boosted:ordinary;
     var depth=new DepthReference(state,settings,new LegacyRandomSource(seed).forkPositional());
     var ne=state.getOrCreateNoise(net.minecraft.world.level.levelgen.Noises.NETHERRACK);
     var wa=state.getOrCreateNoise(wartKey);
     double n=ne.getValue(x,0,z),w=wa.getValue(x,0,z);int d=depth.depth(x,z);
     var pos=new net.minecraft.world.level.ChunkPos(Math.floorDiv(x,16),Math.floorDiv(z,16));
     var chunk=new net.minecraft.world.level.chunk.ProtoChunk(pos,net.minecraft.world.level.chunk.UpgradeData.EMPTY,heights,factory,null);
     for(int y=15;y<=top;y++)chunk.setBlockState(new net.minecraft.core.BlockPos(x,y,z),settings.defaultBlock());
     var surface=new net.minecraft.core.BlockPos(x,top,z);
     if(p[3]==2)chunk.setBlockState(surface,Blocks.BLACKSTONE.defaultBlockState());
     var biomeHolder=r.getOrThrow(warped?net.minecraft.world.level.biome.Biomes.WARPED_FOREST:net.minecraft.world.level.biome.Biomes.CRIMSON_FOREST);
     var manager=new net.minecraft.world.level.biome.BiomeManager((a,b,c)->biomeHolder,net.minecraft.world.level.biome.BiomeManager.obfuscateSeed(seed));
     var marker=(DensityFunctions.BeardifierOrMarker)Class.forName("net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
     var nc=new NoiseChunk(4,state,pos.getMinBlockX(),pos.getMinBlockZ(),settings.noiseSettings(),marker,settings,(a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
     state.surfaceSystem().buildSurface(state,manager,r,false,context,chunk,nc,settings.surfaceRule());
     var got=chunk.getBlockState(surface); var below=chunk.getBlockState(surface.below());
     var expected=p[3]==2?Blocks.BLACKSTONE.defaultBlockState():top<32&&d<=0?settings.defaultFluid():top>=31&&n<.54?(w>=1.17?(warped?Blocks.WARPED_WART_BLOCK:Blocks.NETHER_WART_BLOCK):warped?Blocks.WARPED_NYLIUM:Blocks.CRIMSON_NYLIUM).defaultBlockState():settings.defaultBlock();
     if(got!=expected||below!=settings.defaultBlock())throw new AssertionError(warped+" "+x+" "+z+" "+top+" "+d+" got "+got+" vs "+expected+" below "+below);
     out.printf("forest %b %d %d %d %d %d %016x %016x %s\n",warped,x,z,top,p[3],d,Double.doubleToRawLongBits(n),Double.doubleToRawLongBits(w),got.getBlock());
   }
   }catch(Throwable t){t.printStackTrace(out);throw t;}
 }
 static class DepthReference extends net.minecraft.world.level.levelgen.SurfaceSystem{
   DepthReference(RandomState s,NoiseGeneratorSettings settings,net.minecraft.world.level.levelgen.PositionalRandomFactory r){super(s,settings.defaultBlock(),settings.seaLevel(),r);}
   int depth(int x,int z){return getSurfaceDepth(x,z);}
 }
}
