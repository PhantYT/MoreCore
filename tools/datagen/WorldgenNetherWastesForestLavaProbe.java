// Offline Java 1.21.11 reference: run with the mapped server classpath.
// Native noise columns with an intentionally uniform Wastes or forest biome supplied to SurfaceSystem.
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
class WorldgenNetherWastesForestLavaProbe {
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

   var holders = java.util.List.of(r.getOrThrow(net.minecraft.world.level.biome.Biomes.NETHER_WASTES),r.getOrThrow(net.minecraft.world.level.biome.Biomes.CRIMSON_FOREST),r.getOrThrow(net.minecraft.world.level.biome.Biomes.WARPED_FOREST));
   var marker = (DensityFunctions.BeardifierOrMarker) Class.forName(
       "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
   long[][] samples = {{0,-2048,-2048},{0,-2009,-2048},{0,-1978,-2048},{0,1184,-2005},
       {0,-1891,-2048},{-1,-959,-2048},{-1,-1991,-2048}};
   for(int variant=0;variant<3;variant++) for(var sample:samples) {
     var holder=holders.get(variant);
     long seed=sample[0]; int x=(int)sample[1],z=(int)sample[2];
     var state=RandomState.create(reg,NoiseGeneratorSettings.NETHER,seed);
     var depth=new DepthReference(state,settings,new LegacyRandomSource(seed).forkPositional());
     var selector=state.getOrCreateNoise(variant==0?net.minecraft.world.level.levelgen.Noises.SOUL_SAND_LAYER:net.minecraft.world.level.levelgen.Noises.NETHERRACK);
     var patch=state.getOrCreateNoise(variant==0?net.minecraft.world.level.levelgen.Noises.GRAVEL_LAYER:net.minecraft.world.level.levelgen.Noises.NETHER_WART);
     var pos=new net.minecraft.world.level.ChunkPos(Math.floorDiv(x,16),Math.floorDiv(z,16));
     var manager=new net.minecraft.world.level.biome.BiomeManager(
         (qx,qy,qz)->holder,net.minecraft.world.level.biome.BiomeManager.obfuscateSeed(seed));
     for(int top:new int[]{21,29,30,31}) for(int thickness:new int[]{0,1,2,3,4,7}) {
       var chunk=new net.minecraft.world.level.chunk.ProtoChunk(
         pos,net.minecraft.world.level.chunk.UpgradeData.EMPTY,heights,factory,null);
       for(int y=0;y<=top;y++)chunk.setBlockState(new net.minecraft.core.BlockPos(x,y,z),settings.defaultBlock());
       for(int y=top+1;y<=top+3;y++)chunk.setBlockState(new net.minecraft.core.BlockPos(x,y,z),settings.defaultFluid());
       for(int y=top+4;y<=top+3+thickness;y++)chunk.setBlockState(new net.minecraft.core.BlockPos(x,y,z),settings.defaultBlock());
       StringBuilder before=new StringBuilder(),after=new StringBuilder();
       for(int y=0;y<128;y++)before.append(code(settings,chunk.getBlockState(new net.minecraft.core.BlockPos(x,y,z))));
       var noiseChunk=new NoiseChunk(4,state,pos.getMinBlockX(),pos.getMinBlockZ(),settings.noiseSettings(),
         marker,settings,(a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
       state.surfaceSystem().buildSurface(state,manager,r,false,context,chunk,noiseChunk,settings.surfaceRule());
       for(int y=0;y<128;y++)after.append(code(settings,chunk.getBlockState(new net.minecraft.core.BlockPos(x,y,z))));
       out.printf("%d %d %d %d %d %016x %016x %s %s%n",variant,seed,x,z,depth.depth(x,z),
          Double.doubleToRawLongBits(selector.getValue(x,0,z)),Double.doubleToRawLongBits(patch.getValue(x,0,z)),before,after);
     }
   }
 } catch (Throwable t) { t.printStackTrace(out); throw t; }
 }
 static char code(NoiseGeneratorSettings s,net.minecraft.world.level.block.state.BlockState b) {
   return b==s.defaultBlock()?'n':b==s.defaultFluid()?'l':b.isAir()?'a':b.is(Blocks.BEDROCK)?'b':b.is(Blocks.SOUL_SAND)?'s':b.is(Blocks.GRAVEL)?'g':b.is(Blocks.BASALT)?'t':b.is(Blocks.BLACKSTONE)?'k':b.is(Blocks.SOUL_SOIL)?'o':b.is(Blocks.CRIMSON_NYLIUM)?'c':b.is(Blocks.WARPED_NYLIUM)?'w':b.is(Blocks.NETHER_WART_BLOCK)?'h':b.is(Blocks.WARPED_WART_BLOCK)?'j':'?';
 }
 static class DepthReference extends net.minecraft.world.level.levelgen.SurfaceSystem{
   DepthReference(RandomState s,NoiseGeneratorSettings settings,net.minecraft.world.level.levelgen.PositionalRandomFactory r){super(s,settings.defaultBlock(),settings.seaLevel(),r);}
   int depth(int x,int z){return getSurfaceDepth(x,z);}
 }

}
