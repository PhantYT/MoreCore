import com.mojang.serialization.Lifecycle;
import java.util.HexFormat;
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
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.DensityFunctions;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseChunk;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.WorldGenerationContext;
import net.minecraft.world.level.levelgen.blending.Blender;

// Mapped 1.21.11 registry-only. The official surface builder runs on a discard-only ProtoChunk.
public class WorldgenNetherBedrockMaskProbe {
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
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                var state=RandomState.create(registries,preset,seed);
                var pos=new ChunkPos(-3,3);
                int x0=pos.getMinBlockX(),z0=pos.getMinBlockZ();
                var proto=new ProtoChunk(pos,UpgradeData.EMPTY,height,factory,null);
                var at=new BlockPos.MutableBlockPos();
                for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    var column=generator.getBaseColumn(x0+x,z0+z,height,state);
                    for(int y=0;y<128;y++) proto.setBlockState(at.set(x0+x,y,z0+z),column.getBlock(y),0);
                }
                proto.setBlockState(at.set(x0,0,z0),Blocks.BLACKSTONE.defaultBlockState(),0);
                proto.setBlockState(at.set(x0+1,127,z0),Blocks.AIR.defaultBlockState(),0);
                var base=new boolean[32768];
                for(int y=0;y<128;y++) for(int z=0;z<16;z++) for(int x=0;x<16;x++)
                    base[(y*16+z)*16+x]=proto.getBlockState(at.set(x0+x,y,z0+z)).is(Blocks.NETHERRACK);
                var manager=new BiomeManager((x,y,z)->source.getNoiseBiome(x,y,z,state.sampler()),BiomeManager.obfuscateSeed(seed));
                var noise=new NoiseChunk(4,state,x0,z0,settings.value().noiseSettings(),marker,settings.value(),
                    (a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
                state.surfaceSystem().buildSurface(state,manager,biomeRegistry,false,new WorldGenerationContext(generator,height),
                    proto,noise,settings.value().surfaceRule());
                if(!proto.getBlockState(at.set(x0,0,z0)).is(Blocks.BLACKSTONE) || !proto.getBlockState(at.set(x0+1,127,z0)).isAir())
                    throw new AssertionError("Default-material sentinels changed");
                var f=state.getOrCreateRandomFactory(Identifier.withDefaultNamespace("bedrock_floor"));
                var r=state.getOrCreateRandomFactory(Identifier.withDefaultNamespace("bedrock_roof"));
                long hash=0xcbf29ce484222325L;
                int floor=0,roof=0;
                for(int y=0;y<128;y++) for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    int wx=x0+x,wz=z0+z;
                    boolean actual=proto.getBlockState(at.set(wx,y,wz)).is(Blocks.BEDROCK);
                    boolean selected=y==0||y==127
                        ||(y>=1&&y<=4&&f.at(wx,y,wz).nextFloat()<1.-y/5.)
                        ||(y>=123&&y<=126&&r.at(wx,y,wz).nextFloat()>=1.-(y-122)/5.);
                    if(actual!=(base[(y*16+z)*16+x]&&selected)) throw new AssertionError("Unexpected bedrock bit");
                    if(actual&&y<5) floor++;
                    if(actual&&y>=123) roof++;
                    hash=(hash^(actual?1L:0L))*0x100000001b3L;
                }
                out.printf("bedrock-mask %d %d %d %s%n",seed,floor,roof,hex.toHexDigits(hash));
            }
        }
    }
}
