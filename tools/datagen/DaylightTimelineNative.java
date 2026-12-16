import java.util.List;
import java.util.concurrent.atomic.AtomicLong;
import net.minecraft.SharedConstants;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.resources.RegistryDataLoader;
import net.minecraft.server.Bootstrap;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.repository.ServerPacksSource;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.tags.TagLoader;
import net.minecraft.world.attribute.EnvironmentAttributes;
import net.minecraft.util.Mth;

class DaylightTimelineNative {
    public static void main(String[] args) throws Exception {
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var builtIn = RegistryAccess.fromRegistryOfRegistries(BuiltInRegistries.REGISTRY);
        try (var resources = new MultiPackResourceManager(PackType.SERVER_DATA,
                List.of(ServerPacksSource.createVanillaPackSource()))) {
            var pending = TagLoader.loadTagsForExistingRegistries(resources, builtIn);
            var registries = RegistryDataLoader.load(resources, TagLoader.buildUpdatedLookups(builtIn, pending),
                    RegistryDataLoader.WORLDGEN_REGISTRIES);
            var day = registries.lookupOrThrow(Registries.TIMELINE).getOrThrow(
                    ResourceKey.create(Registries.TIMELINE, Identifier.withDefaultNamespace("day"))).value();
            var ticks = new AtomicLong();
            var brightness = day.createTrackSampler(EnvironmentAttributes.SKY_LIGHT_LEVEL, ticks::get);
            var angle = day.createTrackSampler(EnvironmentAttributes.SUN_ANGLE, ticks::get);
            if (day.periodTicks().orElseThrow() != 24000) throw new AssertionError("unexpected period");
            for (int t = 0; t < 24000; t++) {
                ticks.set(t);
                float light = brightness.applyTimeBased(1f, t);
                float sun = angle.applyTimeBased(0f, t);
                int dark = (int) ((1f - light) * 15f);
                float a = sun * Mth.DEG_TO_RAD;
                float nearestNoon = a < Mth.PI ? 0f : Mth.TWO_PI;
                float eased = a + (nearestNoon - a) * .2f;
                int normal = Mth.clamp(Math.round((15 - dark) * Mth.cos(eased)), 0, 15);
                System.out.printf(java.util.Locale.ROOT, "%d %.9g %.9g %d %d%n", t, light, sun, normal, dark);
            }
        }
    }
}
