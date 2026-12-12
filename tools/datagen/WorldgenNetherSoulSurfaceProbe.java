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

// Mapped 1.21.11 registry-only. Test exact surface signal and controlled Soul Sand Valley platform rows.
public class WorldgenNetherSoulSurfaceProbe {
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
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                var state=RandomState.create(registries,preset,seed);
                var select=state.getOrCreateNoise(Noises.NETHER_STATE_SELECTOR);
                var depths=new Depth(state,seed);
                if (cell[0].equals("nether-surface-signal")) {
                    int x=Integer.parseInt(cell[2]),z=Integer.parseInt(cell[3]);
                    out.printf("nether-surface-signal %d %d %d %d %s%n",seed,x,z,depths.sample(x,z),
                        hex.toHexDigits(Double.doubleToRawLongBits(select.getValue(x,0,z))));
                    continue;
                }
                boolean valley=cell[2].equals("valley");
                var pos=new ChunkPos(-3,3);
                int x0=pos.getMinBlockX(),z0=pos.getMinBlockZ();
                var proto=new ProtoChunk(pos,UpgradeData.EMPTY,height,factory,null);
                var at=new BlockPos.MutableBlockPos();
                for(int y=50;y<80;y++) for(int z=0;z<16;z++) for(int x=0;x<16;x++)
                    proto.setBlockState(at.set(x0+x,y,z0+z),Blocks.NETHERRACK.defaultBlockState(),0);
                proto.setBlockState(at.set(x0,50,z0),Blocks.BLACKSTONE.defaultBlockState(),0);
                var biome=biomeRegistry.getOrThrow(valley?Biomes.SOUL_SAND_VALLEY:Biomes.NETHER_WASTES);
                var manager=new BiomeManager((x,y,z)->biome,BiomeManager.obfuscateSeed(seed));
                var noise=new NoiseChunk(4,state,x0,z0,settings.value().noiseSettings(),marker,settings.value(),
                    (a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
                state.surfaceSystem().buildSurface(state,manager,biomeRegistry,false,new WorldGenerationContext(generator,height),
                    proto,noise,settings.value().surfaceRule());
                long hash=0xcbf29ce484222325L;
                int[] counts=new int[5];
                for(int y=49;y<=80;y++) for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    var actual=proto.getBlockState(at.set(x0+x,y,z0+z));
                    int code=actual.isAir()?0:actual.is(Blocks.NETHERRACK)?1:actual.is(Blocks.SOUL_SAND)?2:
                        actual.is(Blocks.SOUL_SOIL)?3:actual.is(Blocks.BLACKSTONE)?4:-1;
                    int predicted=y==49||y==80?0:y==50&&x==0&&z==0?4:
                        valley&&Math.min(y-49,80-y)<=depths.sample(x0+x,z0+z)+1?
                            (select.getValue(x0+x,0,z0+z)>=0?2:3):1;
                    if(code!=predicted) throw new AssertionError("Unexpected controlled platform material");
                    counts[code]++;
                    hash=(hash^code)*0x100000001b3L;
                }
                out.printf("soul-platform %d %s %d %d %d %s%n",seed,cell[2],counts[1],counts[2],counts[3],hex.toHexDigits(hash));
            }
        }
    }
}
