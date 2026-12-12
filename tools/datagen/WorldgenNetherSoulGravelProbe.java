import com.mojang.serialization.Lifecycle;
import java.util.HexFormat;
import java.util.HashMap;
import java.util.List;
import java.util.Scanner;
import net.minecraft.SharedConstants;
import net.minecraft.core.BlockPos;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.ChunkPos;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.BiomeManager;
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.DensityFunctions;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.LegacyRandomSource;
import net.minecraft.world.level.levelgen.Noises;
import net.minecraft.world.level.levelgen.SurfaceSystem;
import net.minecraft.world.level.levelgen.NoiseChunk;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.WorldGenerationContext;
import net.minecraft.world.level.levelgen.blending.Blender;

// Mapped 1.21.11 registry-only. Official Soul Sand Valley surface builder on a discard-only scaffold.
public class WorldgenNetherSoulGravelProbe {
    static class Depth extends SurfaceSystem {
        Depth(RandomState random,long seed) {
            super(random,Blocks.NETHERRACK.defaultBlockState(),32,new LegacyRandomSource(seed).forkPositional());
        }
        int sample(int x,int z) { return getSurfaceDepth(x,z); }
    }
    public static void main(String[] args) throws Exception {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var registries=VanillaRegistries.createLookup();
        var biomeRegistry=new MappedRegistry<Biome>(Registries.BIOME,Lifecycle.stable());
        registries.lookupOrThrow(Registries.BIOME).listElements().forEach(h->
            biomeRegistry.register(h.key(),h.value(),RegistrationInfo.BUILT_IN));
        biomeRegistry.freeze();
        var factory=PalettedContainerFactory.create(new RegistryAccess.ImmutableRegistryAccess(List.of(biomeRegistry)));
        var preset=NoiseGeneratorSettings.NETHER;
        var settings=registries.lookupOrThrow(Registries.NOISE_SETTINGS).getOrThrow(preset);
        var selector=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.withDefaultNamespace("nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(
            registries.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(selector));
        var generator=new NoiseBasedChunkGenerator(source,settings);
        var height=LevelHeightAccessor.create(0,128);
        var marker=(DensityFunctions.BeardifierOrMarker)Class.forName(
            "net.minecraft.world.level.levelgen.DensityFunctions$BeardifierMarker").getEnumConstants()[0];
        var hex=HexFormat.of();
        var cached=new HashMap<Long,ProtoChunk>();
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                boolean point=cell[0].equals("gravel-point");
                long seed=point?-1:Long.parseLong(cell[1]);
                var state=RandomState.create(registries,preset,seed);
                var patch=state.getOrCreateNoise(Noises.PATCH);
                var at=new BlockPos.MutableBlockPos();
                int x0=-48,z0=48;
                var proto=cached.get(seed);
                if (proto==null) {
                    var pos=new ChunkPos(-3,3);
                    proto=new ProtoChunk(pos,UpgradeData.EMPTY,height,factory,null);
                    for(int z=0;z<16;z++) for(int x=0;x<16;x++)
                        for(int y=12;y<=28+x%8;y++) proto.setBlockState(at.set(x0+x,y,z0+z),Blocks.NETHERRACK.defaultBlockState(),0);
                    proto.setBlockState(at.set(x0+1,29,z0),Blocks.BLACKSTONE.defaultBlockState(),0);
                    var biome=biomeRegistry.getOrThrow(Biomes.SOUL_SAND_VALLEY);
                    var manager=new BiomeManager((x,y,z)->biome,BiomeManager.obfuscateSeed(seed));
                    var noise=new NoiseChunk(4,state,x0,z0,settings.value().noiseSettings(),marker,settings.value(),
                        (a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
                    state.surfaceSystem().buildSurface(state,manager,biomeRegistry,false,new WorldGenerationContext(generator,height),
                        proto,noise,settings.value().surfaceRule());
                    if(!proto.getBlockState(at.set(x0+1,29,z0)).is(Blocks.BLACKSTONE)) throw new AssertionError("Sentinel changed");
                    cached.put(seed,proto);
                }
                if(point) {
                    int x=Integer.parseInt(cell[1]),y=Integer.parseInt(cell[2]),z=Integer.parseInt(cell[3]);
                    var actual=proto.getBlockState(at.set(x,y,z));
                    int code=actual.is(Blocks.SOUL_SAND)?2:actual.is(Blocks.SOUL_SOIL)?3:actual.is(Blocks.GRAVEL)?5:-1;
                    if(code<0 || !proto.getBlockState(at.set(x,y-5,z)).is(Blocks.NETHERRACK) ||
                        proto.getBlockState(at.set(x,12,z)).is(Blocks.GRAVEL)) throw new AssertionError("Wrong layer");
                    out.printf("gravel-point %d %d %d %s %d%n",x,y,z,
                        hex.toHexDigits(Double.doubleToRawLongBits(patch.getValue(x,0,z))),code);
                    continue;
                }
                var depths=new Depth(state,seed);
                var selectorNoise=state.getOrCreateNoise(Noises.NETHER_STATE_SELECTOR);
                long hash=0xcbf29ce484222325L;
                int[] counts=new int[6],byTop=new int[8];
                for(int y=11;y<=36;y++) for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    int wx=x0+x,wz=z0+z,top=28+x%8;
                    var actual=proto.getBlockState(at.set(wx,y,wz));
                    int code=actual.isAir()?0:actual.is(Blocks.NETHERRACK)?1:actual.is(Blocks.SOUL_SAND)?2:
                        actual.is(Blocks.SOUL_SOIL)?3:actual.is(Blocks.BLACKSTONE)?4:actual.is(Blocks.GRAVEL)?5:-1;
                    int depth=depths.sample(wx,wz);
                    boolean ceiling=y-11<=depth+1,floor=top+1-y<=depth+1;
                    int predicted=y<12||y>top?0:y==29&&x==1&&z==0?4:
                        !ceiling&&floor&&top>=29&&top<=33&&patch.getValue(wx,0,wz)>=-0.012?5:
                        ceiling||floor?(selectorNoise.getValue(wx,0,wz)>=0?2:3):1;
                    if(code!=predicted) throw new AssertionError("Unexpected controlled gravel band layer");
                    counts[code]++;
                    if(code==5) byTop[x%8]++;
                    hash=(hash^code)*0x100000001b3L;
                }
                var row=new StringBuilder("gravel-platform "+seed+" "+counts[1]+" "+counts[2]+" "+counts[3]+" "+counts[5]+" "+hex.toHexDigits(hash));
                for(int c:byTop) row.append(' ').append(c);
                out.println(row);
            }
        }
    }
}
