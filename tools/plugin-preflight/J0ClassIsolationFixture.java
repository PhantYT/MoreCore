// Fixed repository-owned classloader proof; no plugin archives or variable class names.
import java.io.IOException;
import java.lang.reflect.InvocationTargetException;

public final class J0ClassIsolationFixture {
    private static final String OWNED = "morecore.bridgefixture.FixedJniCallback";
    private static final String RESOURCE = "/morecore/bridgefixture/FixedJniCallback.class";
    private static final int LIMIT = 8192;

    private static final class OwnedLoader extends ClassLoader {
        private final byte[] fixture;

        OwnedLoader(byte[] fixture) {
            super(null); // retain access to bootstrap platform classes only
            this.fixture = fixture;
        }

        @Override
        protected Class<?> findClass(String name) throws ClassNotFoundException {
            if (!OWNED.equals(name)) throw new ClassNotFoundException();
            return defineClass(name, fixture, 0, fixture.length);
        }
    }

    private static void require(boolean value) {
        if (!value) throw new IllegalStateException("owned class isolation mismatch");
    }

    private static int advance(Class<?> type, int expected, int next) throws ReflectiveOperationException {
        return (int) type.getMethod("advance", int.class, int.class).invoke(null, expected, next);
    }

    // Only the two exact owned callbacks are reachable. Give them their own
    // context just for the call, never for a later callback or the host.
    private static int scopedAdvance(Class<?> type, int expected, int next) throws ReflectiveOperationException {
        Thread caller = Thread.currentThread();
        ClassLoader saved = caller.getContextClassLoader();
        try {
            caller.setContextClassLoader(type.getClassLoader());
            require((boolean) type.getMethod("ownsThreadContext").invoke(null));
            return advance(type, expected, next);
        } finally {
            caller.setContextClassLoader(saved);
        }
    }

    public static void main(String[] args) throws Exception {
        require(args.length == 0);
        byte[] image;
        try (var source = J0ClassIsolationFixture.class.getResourceAsStream(RESOURCE)) {
            if (source == null) throw new IOException("missing owned class bytes");
            image = source.readNBytes(LIMIT + 1);
            require(image.length > 0 && image.length <= LIMIT);
        }
        var a = new OwnedLoader(image);
        var b = new OwnedLoader(image);
        Class<?> left = a.loadClass(OWNED);
        Class<?> right = b.loadClass(OWNED);
        require(left == a.loadClass(OWNED));
        require(left != right && !left.isAssignableFrom(right));
        require(left.getClassLoader() == a && right.getClassLoader() == b);
        require(a.loadClass("java.lang.String") == String.class && b.loadClass("java.lang.String") == String.class);

        require(advance(left, 0, 3) == 3);
        require(advance(right, 0, 8) == 8);
        require(advance(left, 3, 5) == 5);
        require(advance(right, 8, 13) == 13);

        Thread caller = Thread.currentThread();
        ClassLoader original = caller.getContextClassLoader();
        require(scopedAdvance(left, 5, 6) == 6);
        require(caller.getContextClassLoader() == original);
        try {
            scopedAdvance(left, 0, 9);
            throw new IllegalStateException("unexpected successful fixture transition");
        } catch (InvocationTargetException expected) {
            require(expected.getCause() instanceof IllegalStateException);
        }
        require(caller.getContextClassLoader() == original);
        require(scopedAdvance(right, 13, 14) == 14);
        require(caller.getContextClassLoader() == original);
        System.out.println("J0 owned callback context: isolated on entry, restored after success and failure");

        try {
            a.loadClass("morecore.bridgefixture.NotOwned");
            throw new IllegalStateException("unexpected extra class");
        } catch (ClassNotFoundException expected) {
            System.out.println("J0 owned class identity: repeated stable; isolated phase 5/13; platform shared");
        }
    }
}
