import java.util.*;
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.*;
import net.minecraft.world.level.biome.*;
class NetherDecorationStageMap {
    public static void main(String[] args) {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var reg=VanillaRegistries.createLookup();
        var preset=ResourceKey.create(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,Identifier.withDefaultNamespace("nether"));
        var source=MultiNoiseBiomeSource.createFromPreset(reg.lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST).getOrThrow(preset));
        var biomes=source.possibleBiomes().stream().sorted(Comparator.comparing(b->b.unwrapKey().orElseThrow().identifier().toString())).toList();
        var steps=FeatureSorter.buildFeaturesPerStep(source.possibleBiomes().stream().toList(),b->b.value().getGenerationSettings().features(),true);
        var placed=reg.lookupOrThrow(Registries.PLACED_FEATURE);
        var keys=new java.util.IdentityHashMap<Object,String>();
        placed.listElements().forEach(x->keys.put(x.value(),x.key().identifier().toString()));
        out.println(biomes.stream().map(b->b.unwrapKey().orElseThrow().identifier().toString()).toList());
        for(int step=0;step<steps.size();step++){
            var items=steps.get(step);
            for(var feature:items.features()){
                var mask=new StringBuilder();
                for(var b:biomes) mask.append(b.value().getGenerationSettings().hasFeature(feature)?"1":"0");
                out.printf("%d %d %s %s %s%n",step,items.indexMapping().applyAsInt(feature),
                    keys.get(feature),feature.feature().unwrapKey().map(k->k.identifier().toString()).orElse("-"),mask);
            }
        }
    }
}
