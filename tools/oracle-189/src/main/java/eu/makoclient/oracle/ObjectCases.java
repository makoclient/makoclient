package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.block.Block;
import net.minecraft.enchantment.Enchantment;
import net.minecraft.entity.EndCrystalEntity;
import net.minecraft.entity.Entity;
import net.minecraft.entity.ExperienceOrbEntity;
import net.minecraft.entity.FallingBlockEntity;
import net.minecraft.entity.FireworkRocketEntity;
import net.minecraft.entity.ItemEntity;
import net.minecraft.entity.TntEntity;
import net.minecraft.client.MinecraftClient;
import net.minecraft.entity.decoration.ItemFrameEntity;
import net.minecraft.item.map.MapIcon;
import net.minecraft.item.map.MapState;
import net.minecraft.entity.decoration.LeashKnotEntity;
import net.minecraft.entity.decoration.painting.PaintingEntity;
import net.minecraft.entity.projectile.AbstractArrowEntity;
import net.minecraft.entity.projectile.FireballEntity;
import net.minecraft.entity.projectile.FishingBobberEntity;
import net.minecraft.entity.projectile.SmallFireballEntity;
import net.minecraft.entity.projectile.WitherSkullEntity;
import net.minecraft.entity.thrown.EyeOfEnderEntity;
import net.minecraft.entity.thrown.EggEntity;
import net.minecraft.entity.thrown.EnderPearlEntity;
import net.minecraft.entity.thrown.ExperienceBottleEntity;
import net.minecraft.entity.thrown.PotionEntity;
import net.minecraft.entity.thrown.SnowballEntity;
import net.minecraft.entity.vehicle.AbstractMinecartEntity;
import net.minecraft.entity.vehicle.BoatEntity;
import net.minecraft.entity.vehicle.TntMinecartEntity;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Direction;
import net.minecraft.world.World;

/** The boats, items, projectiles and hanging things that ObjectProbe draws. */
final class ObjectCases {
	static final double X = 8.5;
	static final double Y = 200.0;
	static final double Z = 8.5;
	/** Numbers for what has a packet of its own instead of an object type. */
	static final int ORB = -1;
	static final int PAINTING = -2;
	private static final BlockPos AT = new BlockPos(X, Y, Z);
	private static final Direction[] SIDES = {Direction.SOUTH, Direction.WEST, Direction.NORTH, Direction.EAST};
	private static final int FUSE = 80;

	/** An entity with the number, data and angles a server would announce it with. */
	static final class Case {
		final String name;
		final Entity entity;
		final int kind;
		final int data;
		String title = "";
		final Map<String, Float> values = new LinkedHashMap<>();

		Case(String name, Entity entity, int kind, int data) {
			this.name = name;
			this.entity = entity;
			this.kind = kind;
			this.data = data;
		}

		Case turned(float yaw, float pitch) {
			entity.yaw = yaw;
			entity.pitch = pitch;
			return this;
		}

		Case value(String key, float value) {
			values.put(key, value);
			return this;
		}
	}

	private final World world;
	private final List<Case> cases = new ArrayList<>();

	private ObjectCases(World world) {
		this.world = world;
	}

	static List<Case> all(World world) throws ReflectiveOperationException {
		ObjectCases all = new ObjectCases(world);
		all.vehicles();
		all.items();
		all.orbs();
		all.projectiles();
		all.blocks();
		all.hanging();
		return all.cases;
	}

	private Case add(String name, Entity entity, int kind, int data) {
		Case made = new Case(name, entity, kind, data);
		cases.add(made);
		return made;
	}

	private void vehicles() throws ReflectiveOperationException {
		add("boat", new BoatEntity(world, X, Y, Z), 1, 0);
		add("boat-turned", new BoatEntity(world, X, Y, Z), 1, 0).turned(40.0F, 0.0F);
		BoatEntity hit = new BoatEntity(world, X, Y, Z);
		hit.setBubbleWobbleTicks(8);
		hit.setDamageWobbleSide(-1);
		hit.setDamageWobbleStrength(25.0F);
		add("boat-hit", hit, 1, 0).turned(40.0F, 0.0F).value("hit", 7.0F);
		for (int type = 0; type <= 6; type++) {
			add("minecart" + type, cart(type), 10, type).turned(30.0F, type == 0 ? 0.0F : 10.0F);
		}
		AbstractMinecartEntity cart = cart(0);
		cart.setDamageWobbleTicks(8);
		cart.setDamageWobbleSide(-1);
		cart.setDamageWobbleStrength(25.0F);
		add("minecart-hit", cart, 10, 0).turned(30.0F, 0.0F).value("hit", 7.0F);
		AbstractMinecartEntity shown = cart(0);
		shown.setCustomBlock(Block.getStateFromRawId(35 | 14 << 12));
		shown.setCustomBlockOffset(12);
		shown.setCustomBlockPresent(true);
		add("minecart-custom", shown, 10, 0);
		for (int fuse : new int[] {44, 7, 2}) {
			AbstractMinecartEntity tnt = cart(3);
			field(TntMinecartEntity.class, "fuseTicks").setInt(tnt, fuse);
			add("minecart-fuse" + fuse, tnt, 10, 3).value("fuse", fuse);
		}
	}

	private AbstractMinecartEntity cart(int type) {
		for (AbstractMinecartEntity.Type kind : AbstractMinecartEntity.Type.values()) {
			if (kind.getId() == type) {
				return AbstractMinecartEntity.createMinecart(world, X, Y, Z, kind);
			}
		}
		throw new IllegalArgumentException("no cart " + type);
	}

	private void item(String name, int id, int meta, int count, int age, float hover) throws ReflectiveOperationException {
		ItemEntity item = new ItemEntity(world, X, Y, Z, new ItemStack(Item.byRawId(id), count, meta));
		field(ItemEntity.class, "age").setInt(item, age);
		item.hoverHeight = hover;
		add("item-" + name, item, 2, 1).value("age", age).value("hover", hover);
	}

	private void items() throws ReflectiveOperationException {
		int[][] kinds = {{1, 0}, {2, 0}, {18, 1}, {20, 0}, {54, 0}, {130, 0}, {50, 0}, {6, 2}, {31, 1}, {44, 0}, {53, 0}, {85, 0}, {101, 0},
			{76, 0}, {78, 0}, {81, 0}, {106, 0}, {111, 0}, {126, 3}, {139, 0}, {145, 0}, {155, 0}, {162, 1}, {171, 4}, {175, 0}, {175, 5}, {66, 0}, {69, 0}, {95, 3}, {102, 0},
			{116, 0}, {120, 0}, {138, 0}, {146, 0}, {154, 0}, {165, 0}, {260, 0}, {261, 0}, {262, 0}, {264, 0}, {276, 0}, {280, 0}, {298, 0}, {301, 0}, {323, 0}, {324, 0}, {346, 0}, {351, 4}, {355, 0},
			{373, 8193}, {373, 16385}, {383, 50}, {389, 0}, {397, 0}, {397, 3}, {397, 4}, {401, 0}, {416, 0}, {425, 1}};
		for (int[] kind : kinds) {
			item(kind[0] + "-" + kind[1], kind[0], kind[1], 1, 23, 1.0F);
		}
		for (int count : new int[] {2, 17, 33, 64}) {
			item("stones" + count, 1, 0, count, 5, 0.3F);
			item("apples" + count, 260, 0, count, 5, 0.3F);
		}
		int[][] shiny = {{276, 0}, {261, 0}, {322, 1}, {403, 0}, {1, 0}, {298, 0}, {346, 0}};
		for (int[] item : shiny) {
			ItemStack stack = new ItemStack(Item.byRawId(item[0]), 1, item[1]);
			stack.addEnchantment(Enchantment.UNBREAKING, 1);
			ItemEntity entity = new ItemEntity(world, X, Y, Z, stack);
			entity.hoverHeight = 0.3F;
			add("item-shiny-" + item[0], entity, 2, 0).value("hover", 0.3F);
		}
	}

	private void orbs() {
		for (int amount : new int[] {1, 3, 7, 17, 37, 73, 149, 307, 617, 1237, 2477}) {
			ExperienceOrbEntity orb = new ExperienceOrbEntity(world, X, Y, Z, amount);
			orb.renderTicks = amount % 23;
			add("orb" + amount, orb, ORB, amount).value("age", orb.renderTicks);
		}
	}

	private void projectiles() throws ReflectiveOperationException {
		float[][] ways = {{0.0F, 0.0F}, {70.0F, 35.0F}, {-120.0F, -60.0F}, {10.0F, 90.0F}};
		for (float[] way : ways) {
			String turn = "-" + (int) way[0] + "-" + (int) way[1];
			add("arrow" + turn, new AbstractArrowEntity(world, X, Y, Z), 60, 0).turned(way[0], way[1]);
			for (boolean blue : new boolean[] {false, true}) {
				WitherSkullEntity skull = new WitherSkullEntity(world);
				skull.setCharged(blue);
				add("wither-skull" + turn + (blue ? "-blue" : ""), skull, 66, 0).turned(way[0], way[1]);
			}
		}
		AbstractArrowEntity shaking = new AbstractArrowEntity(world, X, Y, Z);
		shaking.shake = 6;
		add("arrow-shaking", shaking, 60, 0).turned(70.0F, 35.0F).value("shake", 5.0F);
		add("snowball", new SnowballEntity(world, X, Y, Z), 61, 0);
		add("egg", new EggEntity(world, X, Y, Z), 62, 0);
		add("fireball", new FireballEntity(world), 63, 0);
		add("small-fireball", new SmallFireballEntity(world), 64, 0);
		add("pearl", new EnderPearlEntity(world, X, Y, Z), 65, 0);
		add("eye", new EyeOfEnderEntity(world, X, Y, Z), 72, 0);
		for (int potion : new int[] {16385, 16420, 16428}) {
			add("potion" + potion, new PotionEntity(world, X, Y, Z, potion), 73, potion);
		}
		add("xp-bottle", new ExperienceBottleEntity(world, X, Y, Z), 75, 0);
		add("firework", new FireworkRocketEntity(world, X, Y, Z, new ItemStack(Item.byRawId(401))), 76, 0);
		add("bobber", new FishingBobberEntity(world), 90, 0);
		for (int age : new int[] {0, 17, 90}) {
			EndCrystalEntity crystal = new EndCrystalEntity(world, X, Y, Z);
			crystal.endCrystalAge = age;
			add("crystal" + age, crystal, 51, 0).value("age", age);
		}
	}

	private void blocks() {
		for (int fuse : new int[] {FUSE, 42, 9, 6, 1}) {
			TntEntity tnt = new TntEntity(world, X, Y, Z, null);
			tnt.fuseTimer = fuse;
			add("tnt" + fuse, tnt, 50, 0).value("age", FUSE - fuse);
		}
		int[][] falling = {{12, 0}, {12, 1}, {13, 0}, {145, 0}, {145, 5}, {145, 10}, {122, 0}, {78, 3}, {35, 14}, {53, 2}};
		for (int[] block : falling) {
			int state = block[0] | block[1] << 12;
			add("falling" + block[0] + "-" + block[1], new FallingBlockEntity(world, X, Y, Z, Block.getStateFromRawId(state)), 70, state);
		}
	}

	/** The number of the map in the frames; see `map_card.rs` in mako-difftest. */
	private static final int MAP = 7;

	private void hanging() {
		for (PaintingEntity.PaintingMotive motive : PaintingEntity.PaintingMotive.values()) {
			painting(motive, 0);
		}
		for (int side = 1; side < SIDES.length; side++) {
			painting(PaintingEntity.PaintingMotive.KEBAB, side);
			painting(PaintingEntity.PaintingMotive.SUNSET, side);
			painting(PaintingEntity.PaintingMotive.SKELETON, side);
			frame("side" + side, side, 0, 0, 0);
			frame("side" + side + "-sword", side, 276, 0, 0);
		}
		frame("empty", 0, 0, 0, 0);
		for (int turn = 0; turn < 8; turn++) {
			frame("turn" + turn, 0, 276, 0, turn);
		}
		int[][] shown = {{1, 0}, {54, 0}, {50, 0}, {85, 0}, {260, 0}, {261, 0}, {298, 0}, {373, 8193}, {397, 0}, {397, 3}, {425, 1}, {347, 0}, {102, 0}, {2, 0}};
		for (int[] item : shown) {
			frame("item" + item[0] + "-" + item[1], 0, item[0], item[1], 0);
		}
		MapState map = new MapState("map_" + MAP);
		for (int i = 0; i < map.colors.length; i++) {
			map.colors[i] = (byte) ((i % 128 / 8 + i / 1024 * 16) % 144);
		}
		for (int i = 0; i < 6; i++) {
			map.icons.put("icon" + i, new MapIcon((byte) (i % 3), (byte) (i * 30 - 80), (byte) (60 - i * 20), (byte) (i * 3)));
		}
		world.replaceState("map_" + MAP, map);
		MinecraftClient.getInstance().gameRenderer.getMapRenderer().updateTexture(map);
		for (int side = 0; side < SIDES.length; side++) {
			frame("map-side" + side, side, 358, MAP, 0);
		}
		for (int turn = 1; turn < 8; turn++) {
			frame("map-turn" + turn, 0, 358, MAP, turn);
		}
		frame("map-unknown", 0, 358, MAP + 1, 0);
		add("knot", new LeashKnotEntity(world, AT), 77, 0);
	}

	private void painting(PaintingEntity.PaintingMotive motive, int side) {
		PaintingEntity painting = new PaintingEntity(world, AT, SIDES[side], motive.name);
		add("painting-" + motive.name + "-side" + side, painting, PAINTING, SIDES[side].getHorizontal()).title = motive.name;
	}

	private void frame(String name, int side, int item, int meta, int turn) {
		ItemFrameEntity frame = new ItemFrameEntity(world, AT, SIDES[side]);
		if (item != 0) {
			frame.setHeldItemStack(new ItemStack(Item.byRawId(item), 1, meta));
		}
		frame.setRotation(turn);
		add("frame-" + name, frame, 71, SIDES[side].getHorizontal());
	}
}
