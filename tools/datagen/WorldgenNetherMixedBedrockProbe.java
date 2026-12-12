import com.google.gson.JsonArray;
import com.google.gson.JsonObject;
import com.mojang.serialization.JsonOps;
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
import net.minecraft.world.level.biome.BiomeManager;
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
import net.minecraft.world.level.levelgen.SurfaceRules;
import net.minecraft.world.level.levelgen.WorldGenerationContext;
import net.minecraft.world.level.levelgen.blending.Blender;

// Mapped 1.21.11 registry-only. Restrict official SurfaceSystem to its original two bedrock rules.
public class WorldgenNetherMixedBedrockProbe {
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
        var ops=registries.createSerializationContext(JsonOps.INSTANCE);
        var full=SurfaceRules.RuleSource.CODEC.encodeStart(ops,settings.value().surfaceRule()).getOrThrow().getAsJsonObject();
        var arr=new JsonArray();
        arr.add(full.getAsJsonArray("sequence").get(0));
        arr.add(full.getAsJsonArray("sequence").get(1));
        var json=new JsonObject();
        json.addProperty("type","minecraft:sequence");
        json.add("sequence",arr);
        var only=SurfaceRules.RuleSource.CODEC.parse(ops,json).getOrThrow();
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                long seed=Long.parseLong(cell[1]);
                int cx=Integer.parseInt(cell[2]),cz=Integer.parseInt(cell[3]);
                var state=RandomState.create(registries,preset,seed);
                var pos=new ChunkPos(cx,cz);
                int x0=pos.getMinBlockX(),z0=pos.getMinBlockZ();
                var restricted=new ProtoChunk(pos,UpgradeData.EMPTY,height,factory,null);
                var complete=new ProtoChunk(pos,UpgradeData.EMPTY,height,factory,null);
                var at=new BlockPos.MutableBlockPos();
                for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    var column=generator.getBaseColumn(x0+x,z0+z,height,state);
                    for(int y=0;y<128;y++) {
                        at.set(x0+x,y,z0+z);
                        restricted.setBlockState(at,column.getBlock(y),0);
                        complete.setBlockState(at,column.getBlock(y),0);
                    }
                }
                var noise=new TestChunk(state,x0,z0,settings.value(),marker);
                var cached=noise.climate(state,settings.value());
                restricted.fillBiomesFromNoise(source,cached);
                complete.fillBiomesFromNoise(source,cached);
                long blockHash=0xcbf29ce484222325L,climateHash=blockHash,biomeHash=blockHash,maskHash=blockHash,postHash=blockHash;
                var before=new int[32768];
                for(int y=0;y<128;y++) for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    var b=restricted.getBlockState(at.set(x0+x,y,z0+z));
                    int code=b.is(Blocks.NETHERRACK)?0:b.is(Blocks.LAVA)&&b.getValue(LiquidBlock.LEVEL)==0?1:b.isAir()?2:-1;
                    if(code<0) throw new AssertionError("Unexpected pre-surface block");
                    before[(y*16+z)*16+x]=code;
                    blockHash=(blockHash^code)*0x100000001b3L;
                }
                int[] biomeCodes=new int[512];
                for(int y=0;y<32;y++) for(int z=0;z<4;z++) for(int x=0;x<4;x++) {
                    var target=cached.sample(cx*4+x,y,cz*4+z);
                    climateHash=(climateHash^target.temperature())*0x100000001b3L;
                    climateHash=(climateHash^target.humidity())*0x100000001b3L;
                    int code=keys.indexOf(restricted.getSection(y/4).getNoiseBiome(x,y%4,z).unwrapKey().orElseThrow());
                    if (code<0) throw new AssertionError("Unexpected Nether biome key");
                    biomeCodes[(y*4+z)*4+x]=code;
                    biomeHash=(biomeHash^code)*0x100000001b3L;
                }
                var manager=new BiomeManager((x,y,z)->source.getNoiseBiome(x,y,z,cached),BiomeManager.obfuscateSeed(seed));
                var context=new WorldGenerationContext(generator,height);
                state.surfaceSystem().buildSurface(state,manager,biomeRegistry,false,context,restricted,noise,only);
                state.surfaceSystem().buildSurface(state,manager,biomeRegistry,false,context,complete,
                    new TestChunk(state,x0,z0,settings.value(),marker),settings.value().surfaceRule());
                int floor=0,roof=0,other=0;
                for(int y=0;y<128;y++) for(int z=0;z<16;z++) for(int x=0;x<16;x++) {
                    int old=before[(y*16+z)*16+x];
                    var b=restricted.getBlockState(at.set(x0+x,y,z0+z));
                    var c=complete.getBlockState(at);
                    int code=b.is(Blocks.NETHERRACK)?0:b.is(Blocks.LAVA)&&b.getValue(LiquidBlock.LEVEL)==0?1:b.isAir()?2:b.is(Blocks.BEDROCK)?3:-1;
                    if(code==3) {
                        if(old!=0 || !c.is(Blocks.BEDROCK)) throw new AssertionError("Unexpected bedrock replacement");
                        if(y<5) floor++; else if(y>=123) roof++; else throw new AssertionError("Unexpected bedrock height");
                    } else if (code!=old || c.is(Blocks.BEDROCK)) throw new AssertionError("Non-bedrock rule escaped its prefix");
                    if(b!=c) other++;
                    maskHash=(maskHash^(code==3?1L:0L))*0x100000001b3L;
                    postHash=(postHash^code)*0x100000001b3L;
                }
                for(int y=0;y<32;y++) for(int z=0;z<4;z++) for(int x=0;x<4;x++) {
                    int code=keys.indexOf(restricted.getSection(y/4).getNoiseBiome(x,y%4,z).unwrapKey().orElseThrow());
                    if(code!=biomeCodes[(y*4+z)*4+x]) throw new AssertionError("Bedrock changed a biome");
                }
                out.printf("nether-mixed-bedrock %d %d %d %s %s %s %s %s %d %d %d%n",seed,cx,cz,
                    hex.toHexDigits(blockHash),hex.toHexDigits(climateHash),hex.toHexDigits(biomeHash),
                    hex.toHexDigits(maskHash),hex.toHexDigits(postHash),floor,roof,other);
            }
        }
    }
}
