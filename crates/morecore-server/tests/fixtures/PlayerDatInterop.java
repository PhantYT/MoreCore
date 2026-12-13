// Owned offline fixture for the Java Edition 1.21.11 item/slot/equipment codecs.
import java.nio.file.Path;
import java.util.Arrays;
import net.minecraft.SharedConstants;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.nbt.DoubleTag;
import net.minecraft.nbt.FloatTag;
import net.minecraft.nbt.ListTag;
import net.minecraft.nbt.NbtAccounter;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.NbtOps;
import net.minecraft.resources.RegistryOps;
import net.minecraft.server.Bootstrap;
import net.minecraft.world.ItemStackWithSlot;
import net.minecraft.world.entity.EntityEquipment;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;

class PlayerDatInterop {
    private static final int[] UUID = {0x2654e3c3, 0x150d3857, 0xa4260b14, 0x1796a4e0};
    private static final String RETAINED = "Профиль 🧭";

    public static void main(String[] args) throws Exception {
        if (args.length != 2) throw new IllegalArgumentException("Expected operation and owned file");
        SharedConstants.tryDetectVersion();
        Bootstrap.bootStrap();
        var ops = RegistryOps.create(NbtOps.INSTANCE, RegistryAccess.fromRegistryOfRegistries(BuiltInRegistries.REGISTRY));
        var path = Path.of(args[1]);
        switch (args[0]) {
            case "write" -> {
                var root = new CompoundTag();
                root.putInt("DataVersion", 4671);
                root.putIntArray("UUID", UUID);
                root.putString("Dimension", "minecraft:overworld");
                root.putInt("playerGameType", 0);
                root.putInt("SelectedItemSlot", 0);
                var pos = new ListTag();
                pos.add(0, DoubleTag.valueOf(1.5));
                pos.add(1, DoubleTag.valueOf(64.0));
                pos.add(2, DoubleTag.valueOf(-31.25));
                root.put("Pos", pos);
                var rot = new ListTag();
                rot.add(0, FloatTag.valueOf(30.0f));
                rot.add(1, FloatTag.valueOf(10.0f));
                root.put("Rotation", rot);
                var inventory = new ListTag();
                inventory.add(0, ItemStackWithSlot.CODEC.encodeStart(ops,
                    new ItemStackWithSlot(0, new ItemStack(Items.STONE, 12))).getOrThrow());
                root.put("Inventory", inventory);
                var equipment = new EntityEquipment();
                equipment.set(EquipmentSlot.OFFHAND, new ItemStack(Items.SHIELD));
                root.put("equipment", EntityEquipment.CODEC.encodeStart(ops, equipment).getOrThrow());
                root.putString("FixtureRetained", RETAINED);
                NbtIo.writeCompressed(root, path);
            }
            case "verify" -> {
                var root = NbtIo.readCompressed(path, NbtAccounter.create(1L << 20));
                var inventory = root.getListOrEmpty("Inventory");
                if (inventory.size() != 2) throw new AssertionError("Unexpected inventory size");
                var first = ItemStackWithSlot.CODEC.parse(ops, inventory.get(0)).getOrThrow();
                var second = ItemStackWithSlot.CODEC.parse(ops, inventory.get(1)).getOrThrow();
                var equipment = EntityEquipment.CODEC.parse(ops, root.get("equipment")).getOrThrow();
                if (first.slot() != 0 || !first.stack().is(Items.STONE) || first.stack().getCount() != 12
                    || second.slot() != 1 || !second.stack().is(Items.APPLE) || second.stack().getCount() != 6
                    || !equipment.get(EquipmentSlot.OFFHAND).is(Items.SHIELD)
                    || !equipment.get(EquipmentSlot.HEAD).is(Items.IRON_HELMET)
                    || equipment.get(EquipmentSlot.HEAD).getCount() != 1
                    || !equipment.get(EquipmentSlot.FEET).isEmpty()
                    || root.getIntOr("SelectedItemSlot", -1) != 1
                    || root.getListOrEmpty("Pos").getDoubleOr(0, 0) != -7.25
                    || !Arrays.equals(root.getIntArray("UUID").orElseThrow(), UUID)
                    || !root.getStringOr("FixtureRetained", "").equals(RETAINED)) {
                    throw new AssertionError("Mojang playerdata codecs did not recover expected post-image");
                }
            }
            default -> throw new IllegalArgumentException("Expected write or verify");
        }
    }
}
