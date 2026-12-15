// Read-only observation of the exact 1.21.11 mapped public scheduler tables.
// This never applies a ChunkStep, starts a world, or constructs a chunk.
import net.minecraft.SharedConstants;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.level.chunk.status.ChunkPyramid;
import net.minecraft.world.level.chunk.status.ChunkStatus;
import java.util.stream.Collectors;

final class WorldgenChunkStatusDependenciesProbe {
    public static void main(String[] args) {
        if (args.length != 0) throw new IllegalArgumentException("no arguments");
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        for (var status : ChunkStatus.getStatusList()) {
            var step = ChunkPyramid.GENERATION_PYRAMID.getStepTo(status);
            String direct = step.directDependencies().asList().stream()
                .map(ChunkStatus::getName).collect(Collectors.joining(","));
            String accumulated = step.accumulatedDependencies().asList().stream()
                .map(ChunkStatus::getName).collect(Collectors.joining(","));
            System.out.printf("%s %d direct=%s accumulated=%s%n",
                status.getName(), step.blockStateWriteRadius(), direct, accumulated);
        }
    }
}
