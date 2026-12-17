// Offline J0 descriptor inspection, not a Bukkit loader. No classes or descriptor libraries load.
// JDK 17+ for descriptor/header reports; --paper-checked requires JDK 25.
// Use a trusted SnakeYAML 2.6 JAR already available:
// java -cp /trusted/snakeyaml-2.6.jar PluginDescriptorInspect.java /fixture/plugin.jar
import java.io.StringReader;
import java.io.ByteArrayInputStream;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.LinkOption;
import java.nio.file.Path;
import java.nio.file.attribute.BasicFileAttributes;
import java.util.ArrayList;
import java.util.HashMap;
import java.util.HashSet;
import java.util.List;
import java.util.Locale;
import java.util.Optional;
import java.util.Set;
import java.util.regex.Pattern;
import java.util.jar.Manifest;
import java.util.zip.CRC32;
import java.util.zip.ZipEntry;
import java.util.zip.ZipFile;

import org.yaml.snakeyaml.LoaderOptions;
import org.yaml.snakeyaml.Yaml;
import org.yaml.snakeyaml.constructor.SafeConstructor;
import org.yaml.snakeyaml.events.AliasEvent;
import org.yaml.snakeyaml.events.NodeEvent;
import org.yaml.snakeyaml.nodes.MappingNode;
import org.yaml.snakeyaml.nodes.Node;
import org.yaml.snakeyaml.nodes.ScalarNode;
import org.yaml.snakeyaml.nodes.SequenceNode;
import org.yaml.snakeyaml.nodes.Tag;

public final class PluginDescriptorInspect {
    private static final long MAX_JAR = 32L * 1024 * 1024;
    private static final int MAX_ENTRIES = 4096;
    private static final int MAX_DESCRIPTOR = 65_536;
    private static final int MAX_CHECKED_CLASS = 2 * 1024 * 1024;
    private static final Pattern NAME = Pattern.compile("[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}");
    private static final Pattern CLASS = Pattern.compile(
        "[A-Za-z_$][A-Za-z0-9_$]*(\\.[A-Za-z_$][A-Za-z0-9_$]*)+"
    );
    private static final Pattern VERSION = Pattern.compile("[A-Za-z0-9][A-Za-z0-9_.+-]{0,63}");
    private static final Pattern API = Pattern.compile("[0-9]{1,3}(\\.[0-9]{1,3}){1,2}");
    private static final Set<String> FIELDS = Set.of(
        "name", "main", "version", "api-version", "depend", "softdepend", "loadbefore", "provides", "load",
        "description", "prefix", "author", "authors", "contributors", "website", "libraries", "commands", "permissions",
        "folia-supported", "default-permission"
    );
    private static final Set<String> COMMAND_FIELDS = Set.of(
        "description", "usage", "aliases", "permission", "permission-message"
    );

    private static final Pattern PERMISSION_NAME = Pattern.compile("[A-Za-z0-9_][A-Za-z0-9_.-]{0,63}(?:[.][*])?");
    private static final Set<String> PERMISSION_FIELDS = Set.of("description", "default", "children");

    private static final Set<String> PAPER_FIELDS = Set.of(
        "name", "main", "version", "api-version", "bootstrapper", "loader", "dependencies", "load",
        "description", "prefix", "author", "authors", "contributors", "website"
    );
    private static final Set<String> PAPER_PHASES = Set.of("bootstrap", "server");
    private static final Set<String> PAPER_DEP_FIELDS = Set.of("load", "required", "join-classpath");

    private static class Refused extends Exception {
        Refused(String reason) { super(reason); }
    }

    private record Metadata(String name, String main, String version, String api,
                            List<String> depend, List<String> softdepend, List<String> loadbefore, List<String> provides, String load, List<String> libraries) { }

    private static void require(boolean valid, String reason) throws Refused {
        if (!valid) throw new Refused(reason);
    }

    private record DescriptorText(String text, boolean legacyPresent) { }
    private record PaperDependency(String phase, String name, String order, boolean required, boolean joinClasspath) { }
    private record PaperMetadata(String name, String main, String version, String api, String bootstrapper,
                                 String loader, String load, List<PaperDependency> dependencies) { }
    private record ClassHeader(int major, int minor, int variant) {
        String variantLabel() { return variant == 0 ? "base" : Integer.toString(variant); }
    }
    private record PaperEntrypoint(String role, String className, ClassHeader header) { }

    private static ZipFile openArchive(Path path) throws Exception {
        // Intended for a stable, caller-supplied fixture path, not a watched directory.
        var attributes = Files.readAttributes(path, BasicFileAttributes.class, LinkOption.NOFOLLOW_LINKS);
        require(attributes.isRegularFile() && attributes.size() <= MAX_JAR, "jar-not-regular-or-too-large");
        return new ZipFile(path.toFile(), StandardCharsets.UTF_8);
    }

    private static DescriptorText descriptor(ZipFile jar, boolean reportPaper) throws Exception {
        require(jar.size() <= MAX_ENTRIES, "too-many-zip-entries");
        ZipEntry legacy = null, paper = null;
        var iter = jar.entries();
        while (iter.hasMoreElements()) {
            var entry = iter.nextElement();
            switch (entry.getName()) {
                case "plugin.yml" -> {
                    require(legacy == null && !entry.isDirectory(), "duplicate-or-invalid-plugin-yml");
                    legacy = entry;
                }
                case "paper-plugin.yml" -> {
                    require(paper == null && !entry.isDirectory(), "duplicate-or-invalid-paper-plugin-yml");
                    paper = entry;
                }
                default -> { } // No other entry is opened or extracted.
            }
        }
        require(reportPaper || paper == null, "paper-descriptor-requires-report-mode");
        ZipEntry chosen = reportPaper ? paper : legacy;
        require(chosen != null, "missing-requested-root-descriptor");
        long declared = chosen.getSize();
        require(declared >= 0 && declared <= MAX_DESCRIPTOR, "descriptor-size");
        byte[] bytes;
        try (var input = jar.getInputStream(chosen)) {
            bytes = input.readNBytes(MAX_DESCRIPTOR + 1);
        }
        require(bytes.length == declared, "descriptor-size-mismatch");
        var crc = new CRC32();
        crc.update(bytes);
        require(crc.getValue() == chosen.getCrc(), "descriptor-crc-mismatch");
        String text = StandardCharsets.UTF_8.newDecoder().decode(ByteBuffer.wrap(bytes)).toString();
        return new DescriptorText(text, legacy != null);
    }

    private static boolean hasMultiReleaseManifest(ZipFile jar) throws Exception {
        ZipEntry chosen = null;
        var entries = jar.entries();
        while (entries.hasMoreElements()) {
            var entry = entries.nextElement();
            if (entry.getName().equalsIgnoreCase("META-INF/MANIFEST.MF")) {
                require(chosen == null && !entry.isDirectory(), "duplicate-or-invalid-manifest");
                chosen = entry;
            }
        }
        if (chosen == null) return false;
        long declared = chosen.getSize();
        require(declared >= 0 && declared <= MAX_DESCRIPTOR, "manifest-size");
        byte[] bytes;
        try (var input = jar.getInputStream(chosen)) {
            bytes = input.readNBytes(MAX_DESCRIPTOR + 1);
        }
        require(bytes.length == declared, "manifest-size-mismatch");
        var crc = new CRC32();
        crc.update(bytes);
        require(crc.getValue() == chosen.getCrc(), "manifest-crc-mismatch");
        var manifest = new Manifest(new ByteArrayInputStream(bytes));
        return "true".equalsIgnoreCase(manifest.getMainAttributes().getValue("Multi-Release"));
    }

    private static final String VERSIONS_PREFIX = "META-INF/versions/";

    private static int candidateVariant(String entry, String wanted, int ceiling) {
        if (ceiling < 9 || !entry.startsWith(VERSIONS_PREFIX)) return 0;
        int slash = entry.indexOf('/', VERSIONS_PREFIX.length());
        if (slash < 0 || !entry.substring(slash + 1).equals(wanted)) return 0;
        var directory = entry.substring(VERSIONS_PREFIX.length(), slash);
        if (!directory.matches("[1-9][0-9]?")) return 0;
        int version = Integer.parseInt(directory);
        return version >= 9 && version <= ceiling ? version : 0;
    }

    private static final String JAVA_PLUGIN_ROLE = "org/bukkit/plugin/java/JavaPlugin";

    private static void requireUnshadowedPaperRoles(ZipFile jar, int ceiling) throws Refused {
        requireUnshadowedRoles(jar, ceiling, List.of(
            JAVA_PLUGIN_ROLE + ".class",
            "io/papermc/paper/plugin/bootstrap/PluginBootstrap.class",
            "io/papermc/paper/plugin/loader/PluginLoader.class"), "archive-defines-paper-api-role");
    }

    private static void requireUnshadowedRoles(ZipFile jar, int ceiling, List<String> anchors, String reason)
            throws Refused {
        var entries = jar.entries();
        while (entries.hasMoreElements()) {
            var name = entries.nextElement().getName();
            for (var anchor : anchors) {
                require(!name.equals(anchor) && candidateVariant(name, anchor, ceiling) == 0,
                    reason);
            }
        }
    }

    private static ClassHeader classHeader(ZipFile jar, String name, int ceiling) throws Exception {
        return classHeader(jar, name, ceiling, null);
    }

    private record ClassSelection(ZipEntry entry, int variant) { }

    private static ClassSelection selectClass(ZipFile jar, String wanted, int ceiling, boolean requireBase)
            throws Refused {
        ZipEntry base = null;
        var versions = new ZipEntry[ceiling + 1];
        var entries = jar.entries();
        while (entries.hasMoreElements()) {
            var entry = entries.nextElement();
            if (entry.getName().equals(wanted)) {
                require(base == null && !entry.isDirectory(), "duplicate-or-invalid-base-main-class");
                base = entry;
            } else {
                int version = candidateVariant(entry.getName(), wanted, ceiling);
                if (version != 0) {
                    require(versions[version] == null && !entry.isDirectory(), "duplicate-or-invalid-versioned-class");
                    versions[version] = entry;
                }
            }
        }
        if (requireBase) require(base != null, "missing-base-main-class");
        ZipEntry chosen = base;
        int variant = 0;
        for (int version = ceiling; version >= 9; --version) {
            if (versions[version] != null) {
                chosen = versions[version];
                variant = version;
                break;
            }
        }
        return chosen == null ? null : new ClassSelection(chosen, variant);
    }

    private static ClassHeader classHeader(ZipFile jar, String name, int ceiling, String checkedRole)
            throws Exception {
        boolean checkedName = checkedRole != null;
        var selected = selectClass(jar, name.replace('.', '/') + ".class", ceiling, true);
        var chosen = selected.entry();
        require(chosen.getSize() >= 8, "truncated-main-class-header");
        byte[] bytes;
        if (checkedName) require(chosen.getSize() <= MAX_CHECKED_CLASS, "checked-class-size");
        try (var input = jar.getInputStream(chosen)) {
            bytes = input.readNBytes(checkedName ? MAX_CHECKED_CLASS + 1 : 8);
        }
        require(bytes.length >= 8, "truncated-main-class-header");
        if (checkedName) {
            require(bytes.length == chosen.getSize(), "checked-class-size-mismatch");
            var crc = new CRC32();
            crc.update(bytes);
            require(crc.getValue() == chosen.getCrc(), "checked-class-crc-mismatch");
        }
        var header = ByteBuffer.wrap(bytes);
        require(header.getInt() == 0xcafebabe, "invalid-main-class-magic");
        int minor = Short.toUnsignedInt(header.getShort());
        int major = Short.toUnsignedInt(header.getShort());
        require(major >= 45, "invalid-main-class-major");
        var result = new ClassHeader(major, minor, selected.variant());
        if (checkedName) {
            checkJavaTarget(result, 25);
            var shape = checkedClassShape(bytes, !"main".equals(checkedRole));
            require(shape.name().equals(name.replace('.', '/')), "checked-class-name-mismatch");
            if ("main".equals(checkedRole)) {
                require(shape.concrete(), "checked-main-class-not-concrete");
            } else {
                require(shape.concrete(), "checked-phase-class-not-concrete");
                require(shape.noArgConstructor(), "checked-phase-class-missing-no-arg-constructor");
            }
        }
        return result;
    }

    private record CheckedShape(String name, boolean concrete, boolean noArgConstructor) { }

    private static CheckedShape checkedClassShape(byte[] bytes, boolean phase) throws Refused {
        require(Runtime.version().feature() == 25, "paper-checked-requires-jdk-25");
        // Resolve only the JDK's parser interfaces, never an archive class.
        // Reflection keeps ordinary descriptor/header mode usable on JDK 17.
        try {
            var parserType = Class.forName("java.lang.classfile.ClassFile");
            var modelType = Class.forName("java.lang.classfile.ClassModel");
            var entryType = Class.forName("java.lang.classfile.constantpool.ClassEntry");
            var parser = parserType.getMethod("of").invoke(null);
            var model = parserType.getMethod("parse", byte[].class).invoke(parser, bytes);
            var entry = modelType.getMethod("thisClass").invoke(model);
            var name = (String) entryType.getMethod("asInternalName").invoke(entry);
            var flagsType = Class.forName("java.lang.classfile.AccessFlags");
            var flags = modelType.getMethod("flags").invoke(model);
            int access = (int) flagsType.getMethod("flagsMask").invoke(flags);
            // ACC_INTERFACE and ACC_ABSTRACT cannot be instantiated by the provider.
            boolean concrete = (access & (0x0200 | 0x0400)) == 0;
            if (!phase) return new CheckedShape(name, concrete, false);
            var methodType = Class.forName("java.lang.classfile.MethodModel");
            var utf8Type = Class.forName("java.lang.classfile.constantpool.Utf8Entry");
            var methodName = methodType.getMethod("methodName");
            var methodDescriptor = methodType.getMethod("methodType");
            var value = utf8Type.getMethod("stringValue");
            boolean noArg = false;
            for (var method : (List<?>) modelType.getMethod("methods").invoke(model)) {
                if ("<init>".equals(value.invoke(methodName.invoke(method)))
                        && "()V".equals(value.invoke(methodDescriptor.invoke(method)))) {
                    noArg = true;
                    break;
                }
            }
            return new CheckedShape(name, concrete, noArg);
        } catch (ReflectiveOperationException e) {
            throw new Refused("invalid-checked-classfile");
        }
    }

    private static void checkJavaTarget(ClassHeader header, Integer release) throws Refused {
        if (release == null) return;
        // A feature release N >= 8 supports classfile majors through N + 44.
        // This is a header-only check for the stock JVM without preview flags.
        require(header.major() <= release + 44, "classfile-major-above-target-java");
        require(header.minor() != 65535, "preview-classfile-not-supported-by-target-check");
        require(header.major() < 56 || header.minor() == 0, "invalid-modern-classfile-minor");
    }

    private static void reportEntrypoint(ZipFile jar, Metadata metadata, Integer release, boolean effective, int ceiling)
            throws Exception {
        var header = classHeader(jar, metadata.main(), ceiling);
        checkJavaTarget(header, release);
        if (release != null) System.out.printf("target-java=%d%n", release);
        if (effective) System.out.printf("entry-version=%s%n", header.variantLabel());
        System.out.printf("%s-entrypoint=%s%nclassfile-major=%d%nclassfile-minor=%d%n",
            effective ? "effective" : "base", metadata.main(), header.major(), header.minor());
    }

    private static PaperEntrypoint paperEntrypoint(ZipFile jar, String role, String name, Integer release, int ceiling)
            throws Exception {
        return paperEntrypoint(jar, role, name, release, ceiling, false);
    }

    private static PaperEntrypoint paperEntrypoint(ZipFile jar, String role, String name, Integer release, int ceiling,
                                                   boolean checkedName) throws Exception {
        try {
            var header = classHeader(jar, name, ceiling, checkedName ? role : null);
            checkJavaTarget(header, release);
            return new PaperEntrypoint(role, name, header);
        } catch (Refused e) {
            // Fixed role and fixed reason only, never raw archive bytes.
            throw new Refused(role + ": " + e.getMessage());
        }
    }

    private static void reportPaperEntrypoints(ZipFile jar, PaperMetadata metadata, Integer release, boolean effective,
                                               int ceiling) throws Exception {
        var entries = new ArrayList<PaperEntrypoint>(3);
        entries.add(paperEntrypoint(jar, "main", metadata.main(), release, ceiling));
        if (!metadata.bootstrapper().isEmpty()) entries.add(paperEntrypoint(jar, "bootstrapper", metadata.bootstrapper(), release, ceiling));
        if (!metadata.loader().isEmpty()) entries.add(paperEntrypoint(jar, "loader", metadata.loader(), release, ceiling));
        // Validate every declared role before emitting any report.
        System.out.println(effective ? "format=paper-effective-entrypoints" : "format=paper-base-entrypoints");
        if (release != null) System.out.printf("target-java=%d%n", release);
        for (var entry : entries) {
            String variant = effective ? ",entry-version:" + entry.header().variantLabel() : "";
            System.out.printf("%s=%s,major:%d,minor:%d%s%n", entry.role(), entry.className(),
                entry.header().major(), entry.header().minor(), variant);
        }
    }

    private static String scalar(Node node, Pattern pattern, int maxLength, boolean numericVersion)
            throws Refused {
        if (!(node instanceof ScalarNode s)) throw new Refused("non-scalar-or-missing-field");
        String v = s.getValue();
        boolean expected = s.getTag().equals(Tag.STR) ||
            (numericVersion && (s.getTag().equals(Tag.INT) || s.getTag().equals(Tag.FLOAT)));
        require(expected && v.length() <= maxLength && pattern.matcher(v).matches(), "invalid-field-value");
        return v;
    }

    private static List<String> dependencies(Node node) throws Refused {
        if (node == null) return List.of();
        if (!(node instanceof SequenceNode s) || !s.getTag().equals(Tag.SEQ)) {
            throw new Refused("dependency-list-required");
        }
        require(s.getValue().size() <= 32, "dependency-list-too-large");
        var folded = new HashSet<String>();
        var output = new ArrayList<String>();
        for (var entry : s.getValue()) {
            String name = scalar(entry, NAME, 64, false);
            require(folded.add(name.toLowerCase(Locale.ROOT)), "duplicate-dependency-identity");
            output.add(name);
        }
        return List.copyOf(output);
    }

    private static final Pattern COORD_PART = Pattern.compile("[A-Za-z0-9]+(?:[._-][A-Za-z0-9]+)*");
    private static final Pattern SNAPSHOT_REV = Pattern.compile(".*-[0-9]{8}\\.[0-9]{6}-[0-9]+");

    private static List<String> libraries(Node node) throws Refused {
        if (node == null) return List.of();
        if (!(node instanceof SequenceNode s) || !s.getTag().equals(Tag.SEQ)) {
            throw new Refused("library-list-required");
        }
        require(s.getValue().size() <= 32, "library-list-too-large");
        var seen = new HashSet<String>();
        var output = new ArrayList<String>();
        for (var entry : s.getValue()) {
            require(entry instanceof ScalarNode && entry.getTag().equals(Tag.STR), "library-string-required");
            String coordinate = ((ScalarNode) entry).getValue();
            require(coordinate.length() <= 194, "library-coordinate-too-large");
            var p = coordinate.split(":", -1);
            require(p.length == 3, "three-field-library-coordinate-required");
            for (var part : p) require(part.length() <= 64 && COORD_PART.matcher(part).matches(), "invalid-library-coordinate");
            require(p[2].charAt(0) >= '0' && p[2].charAt(0) <= '9'
                && !p[2].toLowerCase(Locale.ROOT).contains("snapshot")
                && !SNAPSHOT_REV.matcher(p[2]).matches(), "fixed-library-version-required");
            require(seen.add((p[0] + ":" + p[1]).toLowerCase(Locale.ROOT)), "duplicate-library-identity");
            output.add(coordinate);
        }
        return List.copyOf(output);
    }

    private static void info(Node node, int limit, boolean multiline) throws Refused {
        if (node == null) return;
        if (!(node instanceof ScalarNode s) || !s.getTag().equals(Tag.STR)) {
            throw new Refused("informational-string-required");
        }
        String text = s.getValue();
        require(text.codePointCount(0, text.length()) <= limit, "informational-string-too-large");
        require(text.codePoints().noneMatch(c -> Character.isISOControl(c)
            && !(multiline && c == '\n')), "informational-control-character");
    }

    private static void infoList(Node node) throws Refused {
        if (node == null) return;
        if (!(node instanceof SequenceNode s) || !s.getTag().equals(Tag.SEQ)) {
            throw new Refused("informational-list-required");
        }
        require(s.getValue().size() <= 32, "informational-list-too-large");
        for (var entry : s.getValue()) info(entry, 128, false);
    }

    private static String loadPhase(Node node) throws Refused {
        if (node == null) return "";
        String phase = scalar(node, NAME, 16, false);
        require(phase.equals("STARTUP") || phase.equals("POSTWORLD"), "unsupported-load-phase");
        return phase;
    }

    private static Node compose(String text) throws Refused {
        var limits = new LoaderOptions();
        limits.setAllowDuplicateKeys(false);
        limits.setMaxAliasesForCollections(0);
        limits.setNestingDepthLimit(16);
        limits.setCodePointLimit(MAX_DESCRIPTOR);
        var yaml = new Yaml(new SafeConstructor(limits));
        for (var event : yaml.parse(new StringReader(text))) {
            require(!(event instanceof AliasEvent), "yaml-alias-or-anchor");
            if (event instanceof NodeEvent n) require(n.getAnchor() == null, "yaml-alias-or-anchor");
        }
        // Compose, never load: only inert node types are interpreted by this allowlist.
        return yaml.compose(new StringReader(text));
    }

    private static java.util.Map<String, Node> map(Node node, Set<String> allowed, int cap) throws Refused {
        return map(node, allowed, cap, NAME);
    }

    private static java.util.Map<String, Node> map(Node node, Set<String> allowed, int cap, Pattern keys)
        throws Refused {
        if (!(node instanceof MappingNode m) || !m.getTag().equals(Tag.MAP)) {
            throw new Refused("mapping-required");
        }
        require(m.getValue().size() <= cap, "mapping-too-large");
        var values = new java.util.TreeMap<String, Node>();
        for (var pair : m.getValue()) {
            String key = scalar(pair.getKeyNode(), keys, 64, false);
            require(allowed == null || allowed.contains(key), "field-outside-descriptor-subset");
            require(values.putIfAbsent(key, pair.getValueNode()) == null, "duplicate-field");
        }
        return values;
    }

    private static void informative(java.util.Map<String, Node> values) throws Refused {
        info(values.get("description"), 4096, true);
        info(values.get("prefix"), 128, false);
        info(values.get("author"), 128, false);
        info(values.get("website"), 2048, false);
        infoList(values.get("authors"));
        infoList(values.get("contributors"));
        // Informational fields are not returned, evaluated, logged or used to make requests.
    }

    private static void commandAlias(Node entry, Set<String> labels) throws Refused {
        String alias = scalar(entry, NAME, 64, false);
        require(labels.add(alias.toLowerCase(Locale.ROOT)), "duplicate-command-label");
    }

    private static void commands(Node node) throws Refused {
        if (node == null) return;
        var entries = map(node, null, 64);
        var labels = new HashSet<String>();
        for (String name : entries.keySet()) {
            require(labels.add(name.toLowerCase(Locale.ROOT)), "duplicate-command-label");
        }
        for (var entry : entries.values()) {
            // Bukkit descriptors can declare a bare command label. Accept the
            // genuinely omitted property block, equivalent to {}, without
            // interpreting an explicit null or textual value as a declaration.
            if (entry instanceof ScalarNode scalar && scalar.getTag().equals(Tag.NULL)
                && scalar.getValue().isEmpty()
                && scalar.getStartMark().getIndex() == scalar.getEndMark().getIndex()) continue;
            var fields = map(entry, COMMAND_FIELDS, COMMAND_FIELDS.size());
            info(fields.get("description"), 512, false);
            info(fields.get("usage"), 1024, true);
            info(fields.get("permission"), 128, false);
            info(fields.get("permission-message"), 512, true);
            var aliases = fields.get("aliases");
            if (aliases instanceof SequenceNode list && list.getTag().equals(Tag.SEQ)) {
                require(list.getValue().size() <= 16, "command-alias-list-too-large");
                for (var alias : list.getValue()) commandAlias(alias, labels);
            } else if (aliases != null) {
                commandAlias(aliases, labels);
            }
        }
        // Command labels/text are intentionally not exported or registered in this inspector.
    }

    private static boolean literalYamlBoolean(Node node) {
        return node instanceof ScalarNode s && s.getTag().equals(Tag.BOOL)
            && (s.getValue().equals("true") || s.getValue().equals("false"));
    }

    private static void permissionDefault(Node value) throws Refused {
        if (value == null || literalYamlBoolean(value)) return;
        require(value instanceof ScalarNode && value.getTag().equals(Tag.STR),
            "literal-permission-default-required");
        String text = ((ScalarNode) value).getValue();
        require(text.equals("op") || text.equals("not op"), "unsupported-permission-default");
    }

    private static void permissions(Node node) throws Refused {
        if (node == null) return;
        var entries = map(node, null, 64, PERMISSION_NAME);
        var names = new HashSet<String>();
        for (var entry : entries.entrySet()) {
            require(names.add(entry.getKey().toLowerCase(Locale.ROOT)), "duplicate-permission-name");
            var fields = map(entry.getValue(), PERMISSION_FIELDS, PERMISSION_FIELDS.size());
            info(fields.get("description"), 512, false);
            permissionDefault(fields.get("default"));
            var children = fields.get("children");
            if (children == null) continue;
            var seen = new HashSet<String>();
            if (children instanceof SequenceNode list && list.getTag().equals(Tag.SEQ)) {
                // Implicit children may be named by a bounded list. Like the
                // explicit boolean-map form, this is shape validation only.
                require(list.getValue().size() <= 32, "permission-child-list-too-large");
                for (var child : list.getValue()) {
                    String name = scalar(child, PERMISSION_NAME, 64, false);
                    require(seen.add(name.toLowerCase(Locale.ROOT)), "duplicate-child-permission");
                }
            } else {
                for (var child : map(children, null, 32, PERMISSION_NAME).entrySet()) {
                    require(seen.add(child.getKey().toLowerCase(Locale.ROOT)), "duplicate-child-permission");
                    require(literalYamlBoolean(child.getValue()), "literal-child-permission-required");
                }
            }
        }
        // These declarations are validated only. Nothing here changes access rules.
    }

    private static Metadata parse(String text) throws Refused {
        var values = map(compose(text), FIELDS, FIELDS.size());
        informative(values);
        commands(values.get("commands"));
        permissions(values.get("permissions"));
        // Bukkit's plugin-wide default is inspected, never applied or exported.
        permissionDefault(values.get("default-permission"));
        Node folia = values.get("folia-supported");
        // Validate the plugin.yml declaration without treating it as proof of
        // thread safety or exporting an execution mode to the offline planner.
        require(folia == null || literalYamlBoolean(folia), "literal-folia-supported-boolean-required");
        Node apiVersion = values.get("api-version");
        return new Metadata(
            scalar(values.get("name"), NAME, 64, false),
            scalar(values.get("main"), CLASS, 256, false),
            scalar(values.get("version"), VERSION, 64, true),
            apiVersion == null ? "LEGACY" : scalar(apiVersion, API, 16, true),
            dependencies(values.get("depend")), dependencies(values.get("softdepend")),
            dependencies(values.get("loadbefore")), dependencies(values.get("provides")), loadPhase(values.get("load")), libraries(values.get("libraries"))
        );
    }

    private static boolean paperBoolean(Node node) throws Refused {
        if (node == null) return true;
        if (!(node instanceof ScalarNode s) || !s.getTag().equals(Tag.BOOL) ||
            !(s.getValue().equals("true") || s.getValue().equals("false"))) {
            throw new Refused("literal-paper-dependency-boolean-required");
        }
        return s.getValue().equals("true");
    }

    private static String optionalClass(Node node) throws Refused {
        return node == null ? "" : scalar(node, CLASS, 256, false);
    }

    private static PaperMetadata parsePaper(String text) throws Refused {
        var values = map(compose(text), PAPER_FIELDS, PAPER_FIELDS.size());
        informative(values);
        String name = scalar(values.get("name"), NAME, 64, false);
        String main = scalar(values.get("main"), CLASS, 256, false);
        String version = scalar(values.get("version"), VERSION, 64, true);
        String api = scalar(values.get("api-version"), API, 16, true);
        String bootstrapper = optionalClass(values.get("bootstrapper"));
        String loader = optionalClass(values.get("loader"));
        String load = values.get("load") == null ? "POSTWORLD" : scalar(values.get("load"), NAME, 16, false);
        require(Set.of("STARTUP", "POSTWORLD").contains(load), "invalid-paper-enable-phase");
        var deps = new ArrayList<PaperDependency>();
        if (values.containsKey("dependencies")) {
            var phases = map(values.get("dependencies"), PAPER_PHASES, 2);
            for (var phase : phases.entrySet()) {
                var byName = map(phase.getValue(), null, 32);
                var seen = new HashSet<String>();
                for (var dependency : byName.entrySet()) {
                    require(seen.add(dependency.getKey().toLowerCase(Locale.ROOT)), "duplicate-paper-dependency");
                    require(!dependency.getKey().equalsIgnoreCase(name), "paper-self-dependency");
                    var options = map(dependency.getValue(), PAPER_DEP_FIELDS, 3);
                    Node rawOrder = options.get("load");
                    String order = rawOrder == null ? "UNSPECIFIED" : scalar(rawOrder, NAME, 16, false);
                    require(rawOrder == null || Set.of("BEFORE", "AFTER", "OMIT").contains(order), "invalid-paper-dependency-order");
                    deps.add(new PaperDependency(phase.getKey(), dependency.getKey(), order,
                        paperBoolean(options.get("required")), paperBoolean(options.get("join-classpath"))));
                }
            }
        }
        return new PaperMetadata(name, main, version, api, bootstrapper, loader, load, deps);
    }

    private static void reportPaper(DescriptorText descriptor, PaperMetadata metadata, List<PaperEntrypoint> checked,
                                    boolean lifecycle) {
        // Separate report prefix: the legacy Rust planner must reject this format.
        System.out.printf("format=%s%nlegacy-descriptor-present=%s%nname=%s%nmain=%s%nversion=%s%napi-version=%s%nbootstrapper=%s%nloader=%s%n",
            lifecycle ? "paper-lifecycle-report-v1" : (checked == null ? "paper-report" : "paper-checked-report"), descriptor.legacyPresent(), metadata.name(), metadata.main(), metadata.version(),
            metadata.api(), metadata.bootstrapper(), metadata.loader());
        if (lifecycle) System.out.printf("enable-phase=%s%n", metadata.load());
        if (checked != null) {
            System.out.println("checked-target-java=25");
            for (var entry : checked) {
                System.out.printf("checked.%s=%s,major:%d,minor:%d,entry-version:%s%n", entry.role(), entry.className(),
                    entry.header().major(), entry.header().minor(), entry.header().variantLabel());
            }
        }
        for (var dependency : metadata.dependencies()) {
            System.out.printf("dependency.%s=%s,load:%s,required:%s,join-classpath:%s%n", dependency.phase(),
                dependency.name(), dependency.order(), dependency.required(), dependency.joinClasspath());
        }
    }

    private record RoleAnchor(String name, boolean interfaceType) { }
    private record TypeEdge(String name, boolean interfaceType) { }
    private record LocalType(boolean interfaceType, List<TypeEdge> edges) { }
    private record Ancestry(boolean symbolic, boolean external) {
        Ancestry merge(Ancestry other) {
            return new Ancestry(symbolic || other.symbolic, external || other.external);
        }
        String report() {
            if (symbolic) return external ? "symbolic-match-with-external-edges" : "symbolic-match";
            return external ? "unresolved-external" : "incompatible-local";
        }
    }

    /** Only the selected, bounded archive bytecode. No JAR class is ever defined. */
    private static final class RoleAncestry {
        final ZipFile jar;
        final int ceiling;
        final HashMap<String, Optional<LocalType>> types = new HashMap<>();
        long bytesRead;
        int edgesRead;

        RoleAncestry(ZipFile jar, int ceiling) {
            this.jar = jar;
            this.ceiling = ceiling;
        }

        Optional<LocalType> type(String name) throws Exception {
            var cached = types.get(name);
            if (cached != null) return cached;
            require(types.size() < 128 && name.length() <= 256, "paper-ancestry-type-limit");
            var selected = selectClass(jar, name + ".class", ceiling, false);
            if (selected == null) {
                types.put(name, Optional.empty());
                return Optional.empty();
            }
            var entry = selected.entry();
            long size = entry.getSize();
            require(size >= 8 && size <= MAX_CHECKED_CLASS, "paper-ancestry-class-size");
            bytesRead += size;
            require(bytesRead <= 8L * 1024 * 1024, "paper-ancestry-byte-limit");
            byte[] bytes;
            try (var input = jar.getInputStream(entry)) {
                bytes = input.readNBytes((int) size + 1);
            }
            require(bytes.length == size, "paper-ancestry-class-size-mismatch");
            var crc = new CRC32();
            crc.update(bytes);
            require(crc.getValue() == entry.getCrc(), "paper-ancestry-class-crc-mismatch");
            var header = ByteBuffer.wrap(bytes);
            require(header.getInt() == 0xcafebabe, "paper-ancestry-invalid-class-magic");
            int minor = Short.toUnsignedInt(header.getShort());
            int major = Short.toUnsignedInt(header.getShort());
            require(major >= 45, "paper-ancestry-invalid-class-major");
            checkJavaTarget(new ClassHeader(major, minor, selected.variant()), 25);
            try {
                var parserType = Class.forName("java.lang.classfile.ClassFile");
                var modelType = Class.forName("java.lang.classfile.ClassModel");
                var entryType = Class.forName("java.lang.classfile.constantpool.ClassEntry");
                var flagsType = Class.forName("java.lang.classfile.AccessFlags");
                var nameMethod = entryType.getMethod("asInternalName");
                var parser = parserType.getMethod("of").invoke(null);
                var model = parserType.getMethod("parse", byte[].class).invoke(parser, bytes);
                require(name.equals(nameMethod.invoke(modelType.getMethod("thisClass").invoke(model))),
                    "paper-ancestry-class-name-mismatch");
                var flags = modelType.getMethod("flags").invoke(model);
                int access = (int) flagsType.getMethod("flagsMask").invoke(flags);
                var parent = (Optional<?>) modelType.getMethod("superclass").invoke(model);
                var interfaces = (List<?>) modelType.getMethod("interfaces").invoke(model);
                edgesRead += parent.isPresent() ? interfaces.size() + 1 : interfaces.size();
                require(edgesRead <= 512, "paper-ancestry-edge-limit");
                var edges = new ArrayList<TypeEdge>();
                if (parent.isPresent()) edges.add(new TypeEdge((String) nameMethod.invoke(parent.get()), false));
                for (var edge : interfaces) edges.add(new TypeEdge((String) nameMethod.invoke(edge), true));
                var result = Optional.of(new LocalType((access & 0x0200) != 0, List.copyOf(edges)));
                types.put(name, result);
                return result;
            } catch (ReflectiveOperationException e) {
                throw new Refused("paper-ancestry-invalid-classfile");
            }
        }

        Ancestry walk(TypeEdge edge, RoleAnchor target, int depth, Set<String> visiting, HashMap<String, Ancestry> finished)
                throws Exception {
            require(depth <= 32, "paper-ancestry-depth-limit");
            if (edge.name().equals(target.name())) {
                require(edge.interfaceType() == target.interfaceType(), "paper-ancestry-wrong-edge-kind");
                return new Ancestry(true, false);
            }
            if (edge.name().equals("java/lang/Object")) {
                require(!edge.interfaceType(), "paper-ancestry-wrong-edge-kind");
                return new Ancestry(false, false);
            }
            var existing = type(edge.name());
            if (existing.isEmpty()) return new Ancestry(false, true);
            var local = existing.get();
            require(local.interfaceType() == edge.interfaceType(), "paper-ancestry-wrong-local-edge-kind");
            var cached = finished.get(edge.name());
            if (cached != null) return cached;
            require(visiting.add(edge.name()), "paper-ancestry-cycle");
            var result = new Ancestry(false, false);
            for (var next : local.edges()) result = result.merge(walk(next, target, depth + 1, visiting, finished));
            visiting.remove(edge.name());
            finished.put(edge.name(), result);
            return result;
        }

        Ancestry role(String name, RoleAnchor expected) throws Exception {
            var root = name.replace('.', '/');
            require(type(root).isPresent(), "paper-ancestry-missing-root");
            return walk(new TypeEdge(root, false), expected, 0, new HashSet<>(), new HashMap<>());
        }
    }

    private static void reportPaperRoleAncestry(ZipFile jar, PaperMetadata metadata, int ceiling) throws Exception {
        require(Runtime.version().feature() == 25, "paper-ancestry-requires-jdk-25");
        requireUnshadowedPaperRoles(jar, ceiling);
        var graph = new RoleAncestry(jar, ceiling);
        var reports = new ArrayList<String>(3);
        reports.add("main=" + graph.role(metadata.main(), new RoleAnchor(JAVA_PLUGIN_ROLE, false)).report());
        if (!metadata.bootstrapper().isEmpty())
            reports.add("bootstrapper=" + graph.role(metadata.bootstrapper(),
                new RoleAnchor("io/papermc/paper/plugin/bootstrap/PluginBootstrap", true)).report());
        if (!metadata.loader().isEmpty())
            reports.add("loader=" + graph.role(metadata.loader(),
                new RoleAnchor("io/papermc/paper/plugin/loader/PluginLoader", true)).report());
        System.out.println("format=paper-symbolic-ancestry");
        reports.forEach(System.out::println);
    }

    private static void reportBukkitRoleAncestry(ZipFile jar, Metadata metadata, int ceiling) throws Exception {
        require(Runtime.version().feature() == 25, "bukkit-ancestry-requires-jdk-25");
        requireUnshadowedRoles(jar, ceiling, List.of(JAVA_PLUGIN_ROLE + ".class"),
            "archive-defines-bukkit-api-role");
        classHeader(jar, metadata.main(), ceiling, "main");
        var result = new RoleAncestry(jar, ceiling).role(metadata.main(), new RoleAnchor(JAVA_PLUGIN_ROLE, false));
        System.out.printf("format=bukkit-symbolic-ancestry%nmain=%s%n", result.report());
    }

    public static void main(String[] args) {
        boolean checkedBukkit = args.length == 2 && args[0].equals("--bukkit-checked");
        boolean ancestryBukkit = args.length == 2 && args[0].equals("--bukkit-role-ancestry");
        boolean lifecyclePaper = args.length == 2 && args[0].equals("--paper-lifecycle");
        boolean checkedPaper = lifecyclePaper || (args.length == 2 && args[0].equals("--paper-checked"));
        boolean ancestryPaper = args.length == 2 && args[0].equals("--paper-role-ancestry");
        boolean reportPaper = checkedPaper || ancestryPaper || (args.length == 2 && args[0].equals("--paper"));
        boolean entrypoint = args.length >= 2 && args[0].equals("--entrypoint");
        boolean paperEntrypoints = args.length >= 2 && args[0].equals("--paper-entrypoints");
        boolean readHeaders = entrypoint || paperEntrypoints;
        boolean effective = readHeaders && args.length == 4 && args[1].equals("--effective-java");
        boolean target = effective || (readHeaders && args.length == 4 && args[1].equals("--target-java"));
        boolean singleArchive = args.length == 1 && !args[0].startsWith("--");
        boolean plainHeader = readHeaders && args.length == 2 && !Set.of("--target-java", "--effective-java").contains(args[1]);
        if (!(singleArchive || reportPaper || checkedBukkit || ancestryBukkit || plainHeader || target)) {
            System.err.println("Usage: PluginDescriptorInspect.java [--paper | --paper-checked | --paper-lifecycle | --paper-role-ancestry | --bukkit-checked | --bukkit-role-ancestry | (--entrypoint | --paper-entrypoints) [(--target-java | --effective-java) <8..99>]] <jar>");
            System.exit(2);
        }
        Integer release = null;
        if (target) {
            if (!args[2].matches("[1-9][0-9]?") || Integer.parseInt(args[2]) < 8) {
                System.err.println("Target Java release must be an integer from 8 to 99.");
                System.exit(2);
            }
            release = Integer.parseInt(args[2]);
        }
        try (var jar = openArchive(Path.of(args[args.length - 1]))) {
            var descriptor = descriptor(jar, reportPaper || paperEntrypoints);
            int ceiling = effective && release != null && release >= 9 && hasMultiReleaseManifest(jar) ? release : 0;
            if (reportPaper || paperEntrypoints) {
                var metadata = parsePaper(descriptor.text());
                if (paperEntrypoints) reportPaperEntrypoints(jar, metadata, release, effective, ceiling);
                else if (ancestryPaper) {
                    require(!descriptor.legacyPresent(), "paper-ancestry-requires-pure-paper");
                    reportPaperRoleAncestry(jar, metadata, hasMultiReleaseManifest(jar) ? 25 : 0);
                } else if (checkedPaper) {
                    require(!descriptor.legacyPresent(), "paper-checked-requires-pure-paper");
                    int checkedCeiling = hasMultiReleaseManifest(jar) ? 25 : 0;
                    requireUnshadowedPaperRoles(jar, checkedCeiling);
                    var entries = new ArrayList<PaperEntrypoint>(3);
                    entries.add(paperEntrypoint(jar, "main", metadata.main(), 25, checkedCeiling, true));
                    if (!metadata.bootstrapper().isEmpty()) entries.add(paperEntrypoint(jar, "bootstrapper", metadata.bootstrapper(), 25, checkedCeiling, true));
                    if (!metadata.loader().isEmpty()) entries.add(paperEntrypoint(jar, "loader", metadata.loader(), 25, checkedCeiling, true));
                    reportPaper(descriptor, metadata, entries, lifecyclePaper);
                } else reportPaper(descriptor, metadata, null, false);
                return;
            }
            var m = parse(descriptor.text());
            if (entrypoint) {
                reportEntrypoint(jar, m, release, effective, ceiling);
                return;
            }
            if (ancestryBukkit) {
                reportBukkitRoleAncestry(jar, m, hasMultiReleaseManifest(jar) ? 25 : 0);
                return;
            }
            if (checkedBukkit) {
                var header = classHeader(jar, m.main(), hasMultiReleaseManifest(jar) ? 25 : 0);
                checkJavaTarget(header, 25);
                System.out.printf("format=bukkit-checked-report%nchecked-target-java=25%nchecked.main=%s,major:%d,minor:%d,entry-version:%s%n",
                    m.main(), header.major(), header.minor(), header.variantLabel());
            }
            System.out.printf("name=%s%nmain=%s%nversion=%s%napi-version=%s%ndepend=%s%nsoftdepend=%s%nloadbefore=%s%n",
                m.name(), m.main(), m.version(), m.api(), String.join(",", m.depend()),
                String.join(",", m.softdepend()), String.join(",", m.loadbefore()));
            if (!m.provides().isEmpty()) System.out.printf("provides=%s%n", String.join(",", m.provides()));
            if (!m.load().isEmpty()) System.out.printf("load=%s%n", m.load());
            if (!m.libraries().isEmpty()) System.out.printf("libraries=%s%n", String.join(",", m.libraries()));
        } catch (Refused e) {
            System.err.println("Plugin descriptor refused: " + e.getMessage());
            System.exit(1);
        } catch (Exception e) {
            // Do not echo untrusted archive content or leak the caller's directory.
            System.err.println("Plugin descriptor refused: invalid ZIP, UTF-8 or YAML");
            System.exit(1);
        }
    }
}
