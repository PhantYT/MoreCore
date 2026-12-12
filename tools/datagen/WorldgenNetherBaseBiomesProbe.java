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
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.biome.Climate;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.LiquidBlock;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.ProtoChunk;
import net.minecraft.world.level.chunk.UpgradeData;
import net.minecraft.world.level.levelgen.Aquifer;
import net.minecraft.world.level.levelgen.DensityFunctions;
import net.minecraft.world.level.levelgen.NoiseBasedChunkGenerator;
import net.minecraft.world.level.levelgen.NoiseChunk;
import net.minecraft.world.level.levelgen.NoiseGeneratorSettings;
import net.minecraft.world.level.levelgen.RandomState;
import net.minecraft.world.level.levelgen.blending.Blender;

// Mapped 1.21.11 registry-only. Actual base columns and actual seeded ProtoChunk biome fill.
public class WorldgenNetherBaseBiomesProbe {
    static class TestChunk extends NoiseChunk {
        TestChunk(RandomState state,int x,int z,NoiseGeneratorSettings settings,DensityFunctions.BeardifierOrMarker marker) {
            super(4,state,x,z,settings.noiseSettings(),marker,settings,
                (a,b,c)->new Aquifer.FluidStatus(32,Blocks.LAVA.defaultBlockState()),Blender.empty());
        }
        Climate.Sampler climate(RandomState s, NoiseGeneratorSettings n) {
            return cachedClimateSampler(s.router(),n.spawnTarget());
        }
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
        var keys=List.of(Biomes.NETHER_WASTES,Biomes.SOUL_SAND_VALLEY,Biomes.CRIMSON_FOREST,Biomes.WARPED_FOREST,Biomes.BASALT_DELTAS);
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                int cx=Integer.parseInt(cell[2]),cz=Integer.parseInt(cell[3]);
                var state=RandomState.create(registries,preset,seed);
                var pos=new ChunkPos(cx,cz);
                int x0=pos.getMinBlockX(),z0=pos.getMinBlockZ();
                var proto=new ProtoChunk(pos,UpgradeData.EMPTY,height,factory,null);
                var at=new BlockPos.MutableBlockPos();
                for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    var column=generator.getBaseColumn(x0+x,z0+z,height,state);
                    for(int y=0;y<128;y++) proto.setBlockState(at.set(x0+x,y,z0+z),column.getBlock(y),0);
                }
                var noise=new TestChunk(state,x0,z0,settings.value(),marker);
                var cached=noise.climate(state,settings.value());
                proto.fillBiomesFromNoise(source,cached);
                long blockHash=0xcbf29ce484222325L,climateHash=blockHash,biomeHash=blockHash;
                int[] blocks=new int[3],biomes=new int[5];
                for(int y=0;y<128;y++) for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    var b=proto.getBlockState(at.set(x0+x,y,z0+z));
                    int code=b.is(Blocks.NETHERRACK)?0:b.is(Blocks.LAVA)&&b.getValue(LiquidBlock.LEVEL)==0?1:b.isAir()?2:-1;
                    if(code<0) throw new AssertionError("Unexpected pre-surface block");
                    blocks[code]++;
                    blockHash=(blockHash^code)*0x100000001b3L;
                }
                for(int y=0;y<32;y++) for(int z=0;z<4;z++) for(int x=0;x<4;x++) {
                    var target=cached.sample(cx*4+x,y,cz*4+z);
                    if(!target.equals(state.sampler().sample(cx*4+x,y,cz*4+z)) ||
                        target.continentalness()!=0||target.erosion()!=0||target.depth()!=0||target.weirdness()!=0)
                        throw new AssertionError("Unexpected cached climate");
                    climateHash=(climateHash^target.temperature())*0x100000001b3L;
                    climateHash=(climateHash^target.humidity())*0x100000001b3L;
                    int code=keys.indexOf(proto.getSection(y/4).getNoiseBiome(x,y%4,z).unwrapKey().orElseThrow());
                    if (code<0) throw new AssertionError("Unexpected Nether biome key");
                    biomes[code]++;
                    biomeHash=(biomeHash^code)*0x100000001b3L;
                }
                var row=new StringBuilder("nether-base-biomes "+seed+" "+cx+" "+cz+" "+hex.toHexDigits(blockHash)+" "
                    +hex.toHexDigits(climateHash)+" "+hex.toHexDigits(biomeHash));
                for (int c:blocks) row.append(' ').append(c);
                for (int c:biomes) row.append(' ').append(c);
                out.println(row);
            }
        }
    }
}
