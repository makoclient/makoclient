package eu.makoclient.oracle;

import java.util.ArrayList;
import java.util.List;

/** The mobs that MobProbe draws. */
final class MobCases {
	private static final String[] KINDS = {
		"Creeper", "Skeleton", "Spider", "Giant", "Zombie", "Slime", "Ghast", "PigZombie", "Enderman", "CaveSpider",
		"Silverfish", "Blaze", "LavaSlime", "EnderDragon", "WitherBoss", "Bat", "Witch", "Endermite", "Guardian", "Pig",
		"Sheep", "Cow", "Chicken", "Squid", "Wolf", "MushroomCow", "SnowMan", "Ozelot", "VillagerGolem", "EntityHorse",
		"Rabbit", "Villager",
	};
	private static final String[] BABIES = {"Pig", "Sheep", "Cow", "Chicken", "Wolf", "MushroomCow", "Ozelot", "EntityHorse", "Rabbit", "Villager"};
	private static final int[][] ARMOUR = {{298, 299, 300, 301}, {302, 303, 304, 305}, {306, 307, 308, 309}, {310, 311, 312, 313}, {314, 315, 316, 317}};
	private static final int[] HELD = {267, 261, 280, 1, 54, 346, 397};
	private static final String[] MATERIALS = {"leather", "chain", "iron", "diamond", "gold"};

	static final class Case {
		final String name;
		final String kind;
		final String nbt;
		boolean walking;
		boolean hurt;
		int deathTime;
		float swing;
		/** What MobPoses does with it. */
		String pose = "";
		/** Material of a horse's armour, from iron at 1. */
		int horseArmour;
		boolean saddled;
		/** Held item, boots, leggings, chestplate and helmet. */
		int[] equipment = new int[5];

		Case(String name, String kind, String nbt) {
			this.name = name;
			this.kind = kind;
			this.nbt = "{" + nbt + "}";
		}

		Case walking() {
			walking = true;
			return this;
		}
	}

	private MobCases() {
	}

	private static Case add(List<Case> cases, String name, String kind, String nbt) {
		Case mob = new Case(name, kind, nbt);
		cases.add(mob);
		return mob;
	}

	static List<Case> all() {
		List<Case> cases = new ArrayList<>();
		for (String kind : KINDS) {
			add(cases, kind + "-rest", kind, "");
			add(cases, kind + "-walk", kind, "").walking();
			add(cases, kind + "-hurt", kind, "").hurt = true;
			add(cases, kind + "-dying", kind, "").deathTime = 8;
		}
		for (String kind : BABIES) {
			add(cases, kind + "-baby-rest", kind, "Age:-24000");
			add(cases, kind + "-baby-walk", kind, "Age:-24000").walking();
		}
		for (String kind : new String[] {"Zombie", "PigZombie"}) {
			add(cases, kind + "-baby-rest", kind, "IsBaby:1b");
			add(cases, kind + "-baby-walk", kind, "IsBaby:1b").walking();
		}
		looks(cases);
		horses(cases);
		equipped(cases);
		poses(cases);
		return cases;
	}

	private static void looks(List<Case> cases) {
		for (int dye = 0; dye < 16; dye++) {
			add(cases, "Sheep-dye" + dye, "Sheep", "Color:" + dye + "b");
			add(cases, "Wolf-collar" + dye, "Wolf", "Owner:\"someone\",CollarColor:" + dye + "b");
		}
		add(cases, "Sheep-sheared", "Sheep", "Sheared:1b").walking();
		add(cases, "Wolf-angry", "Wolf", "Angry:1b").walking();
		add(cases, "Wolf-sitting", "Wolf", "Owner:\"someone\",Sitting:1b");
		add(cases, "Ozelot-sitting", "Ozelot", "Owner:\"someone\",Sitting:1b,CatType:2");
		for (int size : new int[] {0, 1, 3}) {
			add(cases, "Slime-size" + size, "Slime", "Size:" + size);
			add(cases, "LavaSlime-size" + size, "LavaSlime", "Size:" + size);
		}
		for (int type = 0; type < 4; type++) {
			add(cases, "Ozelot-type" + type, "Ozelot", "CatType:" + type);
		}
		for (int type : new int[] {0, 1, 2, 3, 4, 5, 99}) {
			add(cases, "Rabbit-type" + type, "Rabbit", "RabbitType:" + type);
		}
		for (int job = 0; job < 5; job++) {
			add(cases, "Villager-job" + job, "Villager", "Profession:" + job);
		}
		add(cases, "Skeleton-wither", "Skeleton", "SkeletonType:1b").walking();
		add(cases, "Zombie-villager", "Zombie", "IsVillager:1b").walking();
		add(cases, "Zombie-villager-baby", "Zombie", "IsVillager:1b,IsBaby:1b").walking();
		add(cases, "Creeper-charged", "Creeper", "powered:1b");
		add(cases, "Guardian-elder", "Guardian", "Elder:1b");
		add(cases, "Pig-saddle", "Pig", "Saddle:1b").walking();
		add(cases, "Bat-hanging", "Bat", "BatFlags:1b");
		add(cases, "Enderman-grass", "Enderman", "carried:2s,carriedData:0s").walking();
		add(cases, "Enderman-stone", "Enderman", "carried:1s,carriedData:3s");
		add(cases, "WitherBoss-weak", "WitherBoss", "HealF:100f");
	}

	private static void horses(List<Case> cases) {
		for (int color = 0; color < 7; color++) {
			add(cases, "EntityHorse-color" + color, "EntityHorse", "Variant:" + color);
		}
		for (int marking = 1; marking < 5; marking++) {
			add(cases, "EntityHorse-marking" + marking, "EntityHorse", "Variant:" + (marking << 8 | 3));
		}
		for (int type = 1; type < 5; type++) {
			add(cases, "EntityHorse-type" + type, "EntityHorse", "Type:" + type);
		}
		for (int armour = 1; armour < 4; armour++) {
			add(cases, "EntityHorse-armour" + armour, "EntityHorse", "Variant:" + (armour << 8 | 1)).horseArmour = armour;
		}
		add(cases, "EntityHorse-saddle", "EntityHorse", "").saddled = true;
		add(cases, "EntityHorse-saddle-walk", "EntityHorse", "").walking().saddled = true;
		add(cases, "EntityHorse-donkey-chests", "EntityHorse", "Type:1,ChestedHorse:1b").walking().saddled = true;
		add(cases, "EntityHorse-mule-chests", "EntityHorse", "Type:2,ChestedHorse:1b");
	}

	private static void poses(List<Case> cases) {
		String[][] poses = {
			{"Creeper", "ignites"}, {"Wolf", "shakes"}, {"Wolf", "begs"}, {"Sheep", "grazes"}, {"EntityHorse", "grazes"},
			{"EntityHorse", "chews"}, {"EntityHorse", "rears"}, {"VillagerGolem", "slams"}, {"VillagerGolem", "gives"},
			{"Rabbit", "hops"}, {"Ozelot", "sneaks"}, {"Ozelot", "sprints"}, {"EnderDragon", "turns"},
			{"Wolf", "drips"}, {"Wolf", "dries"}, {"Slime", "lands"}, {"Slime", "jumps"}, {"LavaSlime", "jumps"}, {"Squid", "dives"},
			{"EntityHorse", "swishes"}, {"EnderDragon", "dies1"}, {"EnderDragon", "dies90"}, {"EnderDragon", "dies185"},
		};
		for (String[] pose : poses) {
			add(cases, pose[0] + "-" + pose[1], pose[0], "").walking().pose = pose[1];
		}
		Case saddled = add(cases, "EntityHorse-saddle-rears", "EntityHorse", "");
		saddled.saddled = true;
		saddled.pose = "rears";
		add(cases, "EntityHorse-baby-grazes", "EntityHorse", "Age:-24000").pose = "grazes";
		add(cases, "Wolf-collar-drips", "Wolf", "Owner:\"someone\",CollarColor:1b").pose = "drips";
		add(cases, "Zombie-converting", "Zombie", "IsVillager:1b,ConversionTime:100");
		add(cases, "WitherBoss-new", "WitherBoss", "Invul:100");
		add(cases, "WitherBoss-blinking", "WitherBoss", "Invul:37");
	}

	private static void equipped(List<Case> cases) {
		for (int i = 0; i < ARMOUR.length; i++) {
			Case zombie = add(cases, "Zombie-" + MATERIALS[i], "Zombie", "").walking();
			for (int slot = 0; slot < 4; slot++) {
				zombie.equipment[4 - slot] = ARMOUR[i][slot];
			}
		}
		Case baby = add(cases, "Zombie-baby-iron", "Zombie", "IsBaby:1b");
		baby.equipment = new int[] {267, 309, 308, 307, 306};
		for (int item : HELD) {
			for (String kind : new String[] {"Zombie", "Skeleton", "PigZombie", "Witch", "Giant"}) {
				add(cases, kind + "-holds" + item, kind, "").equipment[0] = item;
			}
		}
		add(cases, "Zombie-wears-pumpkin", "Zombie", "").equipment[4] = 86;
		add(cases, "Zombie-wears-skull", "Zombie", "").equipment[4] = 397;
		add(cases, "Zombie-baby-wears-pumpkin", "Zombie", "IsBaby:1b").equipment[4] = 86;
		add(cases, "Zombie-villager-wears-pumpkin", "Zombie", "IsVillager:1b").equipment[4] = 86;
		add(cases, "Zombie-villager-wears-skull", "Zombie", "IsVillager:1b").equipment[4] = 397;
		add(cases, "Zombie-villager-iron", "Zombie", "IsVillager:1b").equipment = new int[] {0, 309, 308, 307, 306};
		add(cases, "Skeleton-iron", "Skeleton", "").walking().equipment = new int[] {0, 309, 308, 307, 306};
		Case hurt = add(cases, "Zombie-iron-hurt", "Zombie", "");
		hurt.equipment = new int[] {267, 309, 308, 307, 306};
		hurt.hurt = true;
		for (String kind : new String[] {"Zombie", "Skeleton", "PigZombie", "VillagerGolem"}) {
			add(cases, kind + "-attacks", kind, "").swing = 0.4F;
		}
	}
}
