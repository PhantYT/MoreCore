package morecore.bridgefixture;

/** Own test input, never the live server's representation of an event. */
public final class FixedPlacementRequest {
    private final int x;
    private final int y;
    private final int z;
    private final int dimension;

    public FixedPlacementRequest(int x, int y, int z, int dimension) {
        this.x = x;
        this.y = y;
        this.z = z;
        this.dimension = dimension;
    }

    public int x() { return x; }
    public int y() { return y; }
    public int z() { return z; }
    public int dimension() { return dimension; }

    /** Small fixture policy, not a running world or plugin permission check. */
    public int scopeDecision(int chunkX, int chunkZ) {
        if (dimension < 0 || dimension > 2) return 1;
        if (dimension == 0 ? (y < -64 || y >= 320) : (y < 0 || y >= 256)) return 2;
        if (x < -29_999_999 || x > 29_999_999 || z < -29_999_999 || z > 29_999_999) return 4;
        return Math.floorDiv(x, 16) == chunkX && Math.floorDiv(z, 16) == chunkZ ? 0 : 3;
    }
}
