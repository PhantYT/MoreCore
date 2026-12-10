/*
 * Optional interoperability probe; no listener or game server is started.
 * Generate edited named NBT using MC_CHUNK_NBT_VANILLA_FIXTURE and
 * MC_CHUNK_NBT_RUST_FIXTURE with the ignored Rust vanilla_payload_fixture test.
 * Then run: java -ea --class-path "$MORECORE_VANILLA_CP" MoreCoreCheckChunkData.java edited.nbt
 * MORECORE_VANILLA_CP is the local Mojang-mapped 1.21.11 jar plus its dependencies.
 */
import java.nio.file.Path;
import java.util.List;
import com.mojang.serialization.Lifecycle;
import net.minecraft.core.MappedRegistry;
import net.minecraft.core.RegistrationInfo;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.nbt.NbtIo;
import net.minecraft.world.level.LevelHeightAccessor;
import net.minecraft.world.level.biome.Biome;
import net.minecraft.world.level.biome.Biomes;
import net.minecraft.world.level.chunk.PalettedContainerFactory;
import net.minecraft.world.level.chunk.storage.SerializableChunkData;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.properties.BlockStateProperties;
import net.minecraft.core.Direction;

class MoreCoreCheckChunkData {
  public static void main(String[] args) throws Exception {
    net.minecraft.SharedConstants.tryDetectVersion();
    net.minecraft.server.Bootstrap.bootStrap();
    var plainsAndOthers = new MappedRegistry<Biome>(Registries.BIOME, Lifecycle.stable());
    VanillaRegistries.createLookup().lookupOrThrow(Registries.BIOME).listElements().forEach(b ->
      plainsAndOthers.register(b.key(), b.value(), RegistrationInfo.BUILT_IN));
    var registry = new RegistryAccess.ImmutableRegistryAccess(List.of(plainsAndOthers.freeze()));
    var factory = PalettedContainerFactory.create(registry);
    var chunk = SerializableChunkData.parse(LevelHeightAccessor.create(-64, 384), factory, NbtIo.read(Path.of(args[0])));
    assert chunk != null;
    var section = chunk.sectionData().stream().filter(s -> s.y() == 6).findFirst().orElseThrow().chunkSection();
    var log = section.getBlockState(1, 5, 2);
    assert log.is(Blocks.OAK_LOG) && log.getValue(BlockStateProperties.AXIS) == Direction.Axis.X : log;
    var biome = chunk.sectionData().stream().filter(s -> s.y() == 7).findFirst().orElseThrow().chunkSection()
      .getNoiseBiome(1, 2, 1);
    assert biome.is(Biomes.DESERT) : biome;
    System.out.println("Minecraft Java 1.21.11 SerializableChunkData parsed Rust output: oak log X and desert biome.");
  }
}
