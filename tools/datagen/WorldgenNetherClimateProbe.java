import java.util.Scanner;
import net.minecraft.SharedConstants;
import net.minecraft.core.registries.Registries;
import net.minecraft.data.registries.VanillaRegistries;
import net.minecraft.resources.ResourceKey;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.biome.Climate;
import net.minecraft.world.level.biome.MultiNoiseBiomeSource;
import net.minecraft.world.level.biome.MultiNoiseBiomeSourceParameterList;

// Mapped 1.21.11 registry/source only. Feed the .txt fixture to stdin. No server boot.
public class WorldgenNetherClimateProbe {
    public static void main(String[] args) {
        var out=System.out;
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var preset=MultiNoiseBiomeSourceParameterList.Preset.NETHER;
        var registry=VanillaRegistries.createLookup().lookupOrThrow(Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST);
        var source=MultiNoiseBiomeSource.createFromPreset(registry.getOrThrow(ResourceKey.create(
            Registries.MULTI_NOISE_BIOME_SOURCE_PARAMETER_LIST,preset.id())));
        var published=MultiNoiseBiomeSourceParameterList.knownPresets().get(preset);
        if (published.values().size()!=5) throw new AssertionError("Unexpected preset size");
        int checked=0;
        try (var input=new Scanner(System.in)) {
            while (input.hasNextLine()) {
                var cell=input.nextLine().split(" ");
                if (cell[7].equals("-")) continue; // Java's indexed lookup is history-dependent at ties.
                var f=new float[6];
                for(int i=0;i<6;i++) f[i]=Float.parseFloat(cell[i+1]);
                var q=Climate.target(f[0],f[1],f[2],f[3],f[4],f[5]);
                String found=source.getNoiseBiome(q).unwrapKey().orElseThrow().identifier().toString();
                if (!found.equals(cell[7])
                    || !found.equals(published.findValue(q).identifier().toString())
                    || !found.equals(published.findValueBruteForce(q).identifier().toString())) {
                    throw new AssertionError("No matching official biome for "+String.join(" ",cell));
                }
                checked++;
            }
        }
        var tie=Climate.target(.2f,0,0,0,0,0);
        source.getNoiseBiome(Climate.target(0,0,0,0,0,0));
        var warmedWastes=source.getNoiseBiome(tie).unwrapKey().orElseThrow().identifier().toString();
        source.getNoiseBiome(Climate.target(.9f,0,0,0,0,0));
        var warmedCrimson=source.getNoiseBiome(tie).unwrapKey().orElseThrow().identifier().toString();
        if (checked!=18 || !warmedWastes.equals("minecraft:nether_wastes") ||
            !warmedCrimson.equals("minecraft:crimson_forest")) throw new AssertionError("Unexpected winners");
        out.println("18 unique Nether selections and history-dependent Java tie verified");
    }
}
