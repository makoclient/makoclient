package eu.makoclient.oracle;

import java.util.ArrayList;
import java.util.List;
import net.minecraft.block.entity.BannerBlockEntity.BannerPattern;

/** The blocks with a renderer of their own that TileProbe draws. */
final class TileCases {
	private static final int CHEST = 54;
	private static final int TRAPPED_CHEST = 146;
	private static final int ENDER_CHEST = 130;
	private static final int STANDING_SIGN = 63;
	private static final int WALL_SIGN = 68;
	private static final int SKULL = 144;
	private static final int STANDING_BANNER = 176;
	private static final int WALL_BANNER = 177;
	private static final int SPAWNER = 52;
	private static final int BEACON = 138;
	private static final int ENCHANTING_TABLE = 116;
	private static final int END_PORTAL = 119;
	private static final int IRON = 42;
	private static final int GLASS = 95;
	private static final int PANE = 160;
	private static final int ROTATIONS = 16;
	private static final int DYES = 16;
	private static final int SKULL_TYPES = 5;
	private static final int[] SIDES = {2, 3, 4, 5};
	private static final int[] LID_TICKS = {0, 3, 10};
	private static final String[] NO_TEXT = {"", "", "", ""};

	/** One block, or two that belong together. */
	static final class Case {
		final String name;
		final int state;
		/** Where the second half of a double chest stands. */
		int dx;
		int dz;
		String nbt = "";
		String[] lines = NO_TEXT;
		int lidTicks;
		/** Blocks around it: x, y and z from its place, id and metadata. */
		int[][] around = {};
		/** What the client animates by itself: turn of a spawned mob; or ticks, turn, pages and opening of a book. */
		float[] pose = {};

		Case(String name, int id, int meta) {
			this.name = name;
			state = id << 4 | meta;
		}

		boolean isDouble() {
			return dx != 0 || dz != 0;
		}
	}

	private TileCases() {
	}

	static List<Case> all() {
		List<Case> cases = new ArrayList<>();
		chests(cases);
		signs(cases);
		skulls(cases);
		banners(cases);
		beacons(cases);
		books(cases);
		spawners(cases);
		cases.add(new Case("end-portal", END_PORTAL, 0));
		return cases;
	}

	private static void chests(List<Case> cases) {
		for (int ticks : LID_TICKS) {
			for (int side : SIDES) {
				for (int id : new int[] {CHEST, TRAPPED_CHEST, ENDER_CHEST}) {
					Case single = new Case("chest-" + id + "-side" + side + "-lid" + ticks, id, side);
					single.lidTicks = ticks;
					cases.add(single);
					if (id != ENDER_CHEST) {
						Case pair = new Case("double-" + id + "-side" + side + "-lid" + ticks, id, side);
						pair.lidTicks = ticks;
						pair.dx = side < 4 ? 1 : 0;
						pair.dz = side < 4 ? 0 : 1;
						cases.add(pair);
					}
				}
			}
		}
	}

	private static void sign(List<Case> cases, String name, int id, int meta, String... lines) {
		Case sign = new Case(name, id, meta);
		sign.lines = lines;
		cases.add(sign);
	}

	private static void signs(List<Case> cases) {
		for (int turn = 0; turn < ROTATIONS; turn++) {
			sign(cases, "sign-turn" + turn, STANDING_SIGN, turn, "First line", "2", "", "The fourth");
		}
		for (int side : SIDES) {
			sign(cases, "wall-sign-side" + side, WALL_SIGN, side, "First line", "2", "", "The fourth");
		}
		sign(cases, "sign-blank", STANDING_SIGN, 0, NO_TEXT);
		sign(cases, "sign-full", STANDING_SIGN, 0, "WWWWWWWWWWWWWWW", "iiiiiiiiiiiiiiiiiiiiii", "A line too long to fit", "#@&%$()[]{}<>");
		sign(cases, "sign-colours", STANDING_SIGN, 0, "\u00a70A\u00a71B\u00a72C\u00a73D\u00a74E\u00a75F\u00a76G\u00a77H", "\u00a78A\u00a79B\u00a7aC\u00a7bD\u00a7cE\u00a7dF\u00a7eG\u00a7fH", "\u00a74red \u00a7rplain", "\u00a7l\u00a71bold");
		sign(cases, "sign-styles", STANDING_SIGN, 0, "\u00a7lBold \u00a7rnot", "\u00a7oItalic text", "\u00a7nUnderlined", "\u00a7mStruck\u00a7r \u00a7l\u00a7n\u00a7oall");
		sign(cases, "sign-letters", STANDING_SIGN, 0, "\u00e4\u00f6\u00fc\u00df \u00e9\u00e8 \u00f1", "\u041f\u0440\u0438\u0432\u0435\u0442", "\u4f60\u597d", "\u2588\u2591 \u2665");
	}

	private static void skulls(List<Case> cases) {
		for (int type = 0; type < SKULL_TYPES; type++) {
			for (int turn = 0; turn < ROTATIONS; turn += type == 0 ? 1 : 5) {
				Case skull = new Case("skull" + type + "-turn" + turn, SKULL, 1);
				skull.nbt = "{SkullType:" + type + "b,Rot:" + turn + "b}";
				cases.add(skull);
			}
			for (int side : SIDES) {
				Case skull = new Case("skull" + type + "-side" + side, SKULL, side);
				skull.nbt = "{SkullType:" + type + "b,Rot:0b}";
				cases.add(skull);
			}
		}
	}

	private static void banner(List<Case> cases, String name, int id, int meta, int base, String patterns) {
		Case banner = new Case(name, id, meta);
		banner.nbt = "{Base:" + base + ",Patterns:[" + patterns + "]}";
		cases.add(banner);
	}

	private static void banners(List<Case> cases) {
		for (int turn = 0; turn < ROTATIONS; turn++) {
			banner(cases, "banner-turn" + turn, STANDING_BANNER, turn, 1, "{Pattern:\"cre\",Color:15}");
		}
		for (int side : SIDES) {
			banner(cases, "wall-banner-side" + side, WALL_BANNER, side, 4, "{Pattern:\"cre\",Color:0}");
		}
		for (int dye = 0; dye < DYES; dye++) {
			banner(cases, "banner-dye" + dye, STANDING_BANNER, 0, dye, "{Pattern:\"cs\",Color:" + (DYES - 1 - dye) + "}");
		}
		for (BannerPattern pattern : BannerPattern.values()) {
			if (pattern != BannerPattern.BASE) {
				banner(cases, "banner-" + pattern.getId(), STANDING_BANNER, 0, 15, "{Pattern:\"" + pattern.getId() + "\",Color:11}");
			}
		}
		banner(cases, "banner-plain", STANDING_BANNER, 0, 15, "");
		banner(cases, "banner-layers", STANDING_BANNER, 0, 0, "{Pattern:\"gra\",Color:12},{Pattern:\"bri\",Color:3},{Pattern:\"flo\",Color:11},{Pattern:\"bo\",Color:5}");
	}

	private static void beacon(List<Case> cases, String name, int[]... above) {
		Case beacon = new Case(name, BEACON, 0);
		List<int[]> around = new ArrayList<>();
		for (int x = -1; x <= 1; x++) {
			for (int z = -1; z <= 1; z++) {
				around.add(new int[] {x, -1, z, IRON, 0});
			}
		}
		for (int[] glass : above) {
			around.add(new int[] {0, glass[0], 0, glass[1], glass[2]});
		}
		beacon.around = around.toArray(new int[0][]);
		cases.add(beacon);
	}

	private static void beacons(List<Case> cases) {
		beacon(cases, "beacon-white");
		beacon(cases, "beacon-red", new int[] {1, GLASS, 14});
		beacon(cases, "beacon-mixed", new int[] {1, GLASS, 14}, new int[] {2, PANE, 4}, new int[] {3, GLASS, 11});
		beacon(cases, "beacon-same", new int[] {2, GLASS, 5}, new int[] {3, GLASS, 5});
	}

	private static void books(List<Case> cases) {
		float[][] poses = {{0, 0, 0, 0}, {7, 0.5F, 0.3F, 1}, {40, -2, 2.9F, 1}, {100, 3, -1.4F, 0.6F}, {260, 1.2F, 0.55F, 0.3F}};
		for (float[] pose : poses) {
			Case book = new Case("book-" + (int) pose[0], ENCHANTING_TABLE, 0);
			book.pose = pose;
			cases.add(book);
		}
	}

	private static void spawners(List<Case> cases) {
		String[] mobs = {"Pig", "Zombie", "Skeleton", "Spider", "CaveSpider", "Blaze", "Silverfish", "Creeper", "Enderman", "Ghast", "Witch", "Sheep", "Wolf", "VillagerGolem", "Squid", "Bat", "Slime", "LavaSlime", "EntityHorse", "Chicken", "Rabbit"};
		for (int i = 0; i < mobs.length; i++) {
			Case spawner = new Case("spawner-" + mobs[i], SPAWNER, 0);
			spawner.nbt = "{EntityId:\"" + mobs[i] + "\"}";
			spawner.pose = new float[] {i * 37.0F};
			cases.add(spawner);
		}
	}
}
