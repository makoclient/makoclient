package eu.makoclient.oracle;

import java.util.ArrayList;
import java.util.List;
import net.minecraft.enchantment.Enchantment;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.nbt.NbtCompound;

/** The players and armour stands that PlayerProbe draws. */
final class PlayerCases {
	/** Steve, or Alex with slim arms. */
	static final int NO_SKIN = -1;
	private static final int ALL_PARTS = 127;
	private static final int[] HELMETS = {298, 302, 306, 310, 314};
	private static final String[] SUITS = {"leather", "chain", "iron", "diamond", "gold"};
	private static final int[] HELD = {1, 5, 20, 31, 50, 54, 69, 76, 81, 106, 145, 261, 264, 267, 276, 280, 293, 323, 346, 355, 373, 397, 425};

	static final class Case {
		final String name;
		final boolean stand;
		final ItemStack[] items = new ItemStack[5];
		String nbt = "{}";
		int skin = NO_SKIN;
		int parts = ALL_PARTS;
		int death;
		int bed = -1;
		int arrows;
		int used;
		boolean slim;
		boolean cape;
		boolean hurt;
		boolean sneaking;
		boolean riding;
		boolean spectator;
		boolean ghost;
		boolean cast;
		boolean label;
		boolean ears;
		float body;
		float head;
		float pitch;
		float limb;
		float amount;
		float swing;
		float stride;
		float speed;
		double[] capeAt = {0.0, 0.0, 0.0};

		Case(String name, boolean stand) {
			this.name = name;
			this.stand = stand;
		}

		Case turned() {
			body = 35.0F;
			head = 70.0F;
			pitch = 20.0F;
			return this;
		}

		Case walking() {
			limb = 3.7F;
			amount = 0.7F;
			return turned();
		}

		Case sneaking() {
			sneaking = true;
			return this;
		}

		Case slim() {
			slim = true;
			return this;
		}

		Case skin(int skin) {
			this.skin = skin;
			return this;
		}

		Case holding(ItemStack item) {
			items[0] = item;
			return this;
		}

		Case crowned(ItemStack item) {
			items[4] = item;
			return this;
		}

		/** The other pieces have the numbers after the helmet, from top to bottom. */
		Case suit(int helmet, boolean shiny) {
			for (int piece = 0; piece < 4; piece++) {
				items[4 - piece] = item(helmet + piece, 0, shiny);
			}
			return this;
		}
	}

	private final List<Case> cases = new ArrayList<>();

	private PlayerCases() {
	}

	static List<Case> all() {
		PlayerCases cases = new PlayerCases();
		cases.skins();
		cases.poses();
		cases.gear();
		cases.using();
		cases.capes();
		cases.stands();
		return cases.cases;
	}

	private static ItemStack item(int id, int damage, boolean shiny) {
		ItemStack stack = new ItemStack(Item.byRawId(id), 1, damage);
		if (shiny) {
			stack.addEnchantment(Enchantment.UNBREAKING, 1);
		}
		return stack;
	}

	private static ItemStack item(int id) {
		return item(id, 0, false);
	}

	private static ItemStack dyed(int id, int color) {
		ItemStack stack = item(id);
		NbtCompound display = new NbtCompound();
		display.putInt("color", color);
		NbtCompound nbt = new NbtCompound();
		nbt.put("display", display);
		stack.setNbt(nbt);
		return stack;
	}

	private Case player(String name) {
		Case player = new Case(name, false);
		cases.add(player);
		return player;
	}

	private Case stand(String name, String nbt) {
		Case stand = new Case(name, true);
		stand.nbt = nbt;
		stand.body = 35.0F;
		cases.add(stand);
		return stand;
	}

	private void skins() {
		player("steve");
		player("alex").slim();
		for (int skin = 0; skin < 3; skin++) {
			player("skin" + skin).skin(skin);
			player("skin" + skin + "-slim").skin(skin).slim();
		}
		for (int part = 1; part < 7; part++) {
			player("part" + part).skin(0).parts = 1 << part;
		}
	}

	private void poses() {
		player("walk").walking().skin(0);
		player("walk-slim").walking().skin(0).slim();
		player("sneak").walking().skin(0).sneaking();
		player("sneak-still").sneaking();
		player("ride").turned().riding = true;
		player("ride-sneak").sneaking().riding = true;
		for (int swing = 1; swing < 4; swing++) {
			player("swing" + swing).turned().swing = swing * 0.25F;
		}
		player("swing-sword").walking().holding(item(276)).swing = 0.4F;
		player("swing-sneak").walking().sneaking().holding(item(276)).swing = 0.4F;
		player("hurt").turned().hurt = true;
		player("hurt-suit").suit(306, true).holding(item(267)).hurt = true;
		player("dying").turned().death = 7;
		player("dead").death = 20;
		for (int facing = 0; facing < 4; facing++) {
			player("bed" + facing).skin(0).bed = facing;
		}
		player("bed-suit").suit(310, false).holding(item(276)).bed = 1;
		player("spectator").turned().skin(0).spectator = true;
		player("ghost").turned().ghost = true;
		player("ghost-suit").suit(306, false).holding(item(267)).ghost = true;
		player("arrows").walking().arrows = 12;
		player("arrows-slim").slim().arrows = 6;
		player("arrows-sneak").sneaking().arrows = 6;
		player("ears").turned().skin(0).ears = true;
		player("label").label = true;
		player("label-sneak").sneaking().label = true;
	}

	private void gear() {
		for (int suit = 0; suit < SUITS.length; suit++) {
			player("suit-" + SUITS[suit]).suit(HELMETS[suit], false);
			player("shiny-" + SUITS[suit]).suit(HELMETS[suit], true);
			player("shiny-walk-" + SUITS[suit]).walking().skin(0).suit(HELMETS[suit], true);
		}
		player("suit-sneak").walking().sneaking().suit(310, true);
		player("suit-slim").walking().slim().suit(306, false);
		Case dyed = player("suit-dyed");
		for (int piece = 0; piece < 4; piece++) {
			dyed.items[4 - piece] = dyed(298 + piece, 0x3366CC + piece * 0x201000);
		}
		for (int id : HELD) {
			player("hold-" + id).holding(item(id));
			player("hold-walk-" + id).walking().holding(item(id)).slim = id % 2 == 0;
		}
		player("hold-sneak").walking().sneaking().holding(item(276));
		player("hold-sneak-slim").walking().sneaking().slim().holding(item(1));
		player("hold-shiny").walking().holding(item(276, 0, true));
		for (int id : new int[] {1, 86, 20, 44, 54, 31}) {
			player("head-" + id).turned().crowned(item(id));
		}
		for (int kind = 0; kind < 5; kind++) {
			player("head-skull" + kind).turned().crowned(item(397, kind, false));
		}
		player("head-sneak").turned().sneaking().crowned(item(86));
	}

	private void using() {
		player("block").turned().holding(item(276)).used = 10;
		player("block-shiny").walking().holding(item(268, 0, true)).used = 10;
		for (int drawn : new int[] {1, 14, 18, 30}) {
			player("bow" + drawn).turned().holding(item(261)).used = drawn;
		}
		player("bow-sneak").turned().sneaking().holding(item(261)).used = 20;
		player("eat").turned().holding(item(364)).used = 10;
		player("cast").turned().holding(item(346)).cast = true;
		player("cast-shiny").turned().holding(item(346, 0, true)).cast = true;
		player("cast-sword").turned().holding(item(276)).cast = true;
	}

	private void capes() {
		player("cape").cape = true;
		double[][] moved = {{0.0, 0.0, -0.4}, {0.3, 0.2, -0.2}, {-0.3, -0.6, 0.3}, {0.1, 2.0, -0.9}};
		for (int i = 0; i < moved.length; i++) {
			Case player = player("cape" + i).walking();
			player.cape = true;
			player.capeAt = moved[i];
			player.stride = 0.1F * i;
			player.speed = 0.8F * i;
		}
		player("cape-sneak").turned().sneaking().cape = true;
		player("cape-suit").suit(306, false).cape = true;
	}

	private void stands() {
		String posed = "Pose:{Head:[20f,30f,10f],Body:[5f,15f,3f],LeftArm:[-40f,10f,-20f],RightArm:[-75f,0f,15f],LeftLeg:[-20f,5f,-8f],RightLeg:[25f,-5f,6f]}";
		stand("stand", "{}").body = 0.0F;
		stand("stand-arms", "{ShowArms:1b}");
		stand("stand-bare", "{NoBasePlate:1b,ShowArms:1b}");
		stand("stand-small", "{Small:1b,ShowArms:1b}");
		stand("stand-posed", "{ShowArms:1b," + posed + "}");
		stand("stand-small-posed", "{Small:1b,ShowArms:1b," + posed + "}");
		String[] looks = {"{ShowArms:1b," + posed + "}", "{Small:1b,ShowArms:1b," + posed + "}", "{Invisible:1b," + posed + "}", "{}"};
		for (int look = 0; look < looks.length; look++) {
			stand("stand-suit" + look, looks[look]).suit(310, look == 0).holding(item(276));
			stand("stand-head" + look, looks[look]).crowned(item(86)).holding(item(1));
			stand("stand-skull" + look, looks[look]).crowned(item(397, 2, false));
		}
		stand("stand-hold-small", "{Small:1b}").holding(item(276));
		stand("stand-marker", "{Marker:1b}");
	}
}
