package eu.makoclient.oracle;

import com.google.gson.annotations.SerializedName;
import java.util.ArrayList;
import java.util.List;

final class Scenario {
	String name;
	Start start;
	int settle = 20;
	boolean creative;
	boolean adventure;
	boolean spectator;
	boolean wire;
	boolean particles;
	boolean fall;
	boolean loose;
	boolean elytra;
	boolean riptide;
	boolean swim;
	boolean combat;
	/** Writes the position and motion of every scenario entity each tick. */
	@SerializedName("record_targets")
	boolean recordTargets;
	@SerializedName("held_state")
	boolean heldState;
	int selected;
	int food = 20;
	int[][] probe = new int[0][];
	List<Stack> hotbar = new ArrayList<>();
	List<Stack> armor = new ArrayList<>();
	List<Stack> inventory = new ArrayList<>();
	Stack offhand;
	List<Effect> effects = new ArrayList<>();
	List<Event> events = new ArrayList<>();
	List<Box> blocks = new ArrayList<>();
	List<Step> steps = new ArrayList<>();
	List<Target> entities = new ArrayList<>();
	Mount mount;

	static final class Start {
		double x;
		double y;
		double z;
		float yaw;
		float pitch;
	}

	static final class Stack {
		int slot;
		String item;
		int count = 1;
		Ench[] ench = new Ench[0];
		String name;
	}

	static final class Ench {
		String id;
		int level = 1;
	}

	static final class Effect {
		String effect;
		int amplifier;
		int duration = 1000000;
	}

	static final class Event {
		int tick;
		@SerializedName("held_slot")
		Integer heldSlot;
		Effect effect;
		@SerializedName("remove_effect")
		String removeEffect;
		Abilities abilities;
		Attribute attribute;
		String gamemode;
		double[] velocity;
		Boolean mount;
		@SerializedName("server_motion")
		double[] serverMotion;
		@SerializedName("server_mob")
		Target serverMob;
		@SerializedName("server_mob_attack")
		Boolean serverMobAttack;
	}

	static final class Abilities {
		Boolean allow;
		Boolean flying;
		@SerializedName("fly_speed")
		Float flySpeed;
		@SerializedName("walk_speed")
		Float walkSpeed;
		Boolean invulnerable;
	}

	static final class Attribute {
		String name;
		String uuid;
		double amount;
		String operation = "add_value";
		boolean remove;
	}

	static final class Box {
		int[] from;
		int[] to;
		String state;
	}

	static final class Mount {
		String type = "object";
		String name;
		double x;
		double y;
		double z;
		float yaw;
		boolean saddled;
	}

	static final class Target {
		String type = "player";
		String name;
		double x;
		double y;
		double z;
		int facing = -1;
		boolean saddled;
		String block;
		String item;
	}

	static final class Step {
		int ticks;
		String keys = "";
		Float yaw;
		Float pitch;
		double[] velocity;
		Integer slot;
		Integer input;
	}

	void validate(String file) {
		if (name == null || start == null || steps.isEmpty()) {
			throw new IllegalStateException(file + ": name, start and steps are required");
		}
		for (Box box : blocks) {
			if (box.from == null || box.to == null || box.from.length != 3 || box.to.length != 3) {
				throw new IllegalStateException(file + ": block boxes need from and to [x, y, z]");
			}
			if (box.state == null || box.state.isEmpty()) {
				throw new IllegalStateException(file + ": block boxes need a state like minecraft:stone[waterlogged=true]");
			}
		}
		if (selected < 0 || selected > 8) {
			throw new IllegalStateException(file + ": selected needs 0..8");
		}
		for (Stack stack : hotbar) {
			if (stack.slot < 0 || stack.slot > 8) {
				throw new IllegalStateException(file + ": hotbar slot needs 0..8");
			}
		}
		for (Stack stack : armor) {
			if (stack.slot < 0 || stack.slot > 3) {
				throw new IllegalStateException(file + ": armor slot needs 0..3");
			}
		}
		for (Stack stack : inventory) {
			if (stack.slot < 0 || stack.slot > 26) {
				throw new IllegalStateException(file + ": inventory slot needs 0..26");
			}
		}
		if (mount != null && (mount.name == null || mount.name.isEmpty())) {
			throw new IllegalStateException(file + ": mount needs an entity type name like minecraft:oak_boat");
		}
		for (Stack stack : allStacks()) {
			if (stack.item == null || stack.item.isEmpty()) {
				throw new IllegalStateException(file + ": stacks need an item name like minecraft:stone");
			}
			if (stack.count <= 0 || stack.count > 64) {
				throw new IllegalStateException(file + ": stack count needs 1..64");
			}
		}
		for (Effect effect : effects) {
			if (effect.effect == null || effect.effect.isEmpty()) {
				throw new IllegalStateException(file + ": effects need a name like minecraft:speed");
			}
		}
		for (Event event : events) {
			if (event.tick < 0 || event.tick >= totalTicks()) {
				throw new IllegalStateException(file + ": event tick is outside the scenario");
			}
			if (event.heldSlot != null && (event.heldSlot < 0 || event.heldSlot > 8)) {
				throw new IllegalStateException(file + ": event held slot needs 0..8");
			}
			if (event.velocity != null && event.velocity.length != 3) {
				throw new IllegalStateException(file + ": event velocity needs [x, y, z]");
			}
			if (event.serverMotion != null && event.serverMotion.length != 3) {
				throw new IllegalStateException(file + ": event server_motion needs [x, y, z]");
			}
			if (event.serverMob != null && (event.serverMob.name == null || event.serverMob.name.isEmpty())) {
				throw new IllegalStateException(file + ": event server_mob needs an entity type name");
			}
		}
		for (Target target : entities) {
			boolean known = "player".equals(target.type) || "mob".equals(target.type) && target.name != null
					|| "object".equals(target.type) && target.name != null;
			if (!known) {
				throw new IllegalStateException(file + ": entity type must be player, mob (with name) or object (with name)");
			}
		}
		for (Step step : steps) {
			if (step.ticks <= 0 || !step.keys.matches("[WASDJNRLCUVM]*")) {
				throw new IllegalStateException(file + ": steps need ticks > 0 and keys from WASDJNRLCUVM");
			}
			if (step.input != null && (step.input < 0 || step.input > 127)) {
				throw new IllegalStateException(file + ": step input bitmask needs 0..127");
			}
			if (step.slot != null && (step.slot < 0 || step.slot > 8)) {
				throw new IllegalStateException(file + ": step slot needs 0..8");
			}
			if (step.velocity != null && step.velocity.length != 3) {
				throw new IllegalStateException(file + ": velocity needs [x, y, z]");
			}
		}
	}

	private List<Stack> allStacks() {
		List<Stack> all = new ArrayList<>();
		all.addAll(hotbar);
		all.addAll(armor);
		all.addAll(inventory);
		if (offhand != null) {
			all.add(offhand);
		}
		return all;
	}

	boolean usesItems() {
		if (heldState) {
			return true;
		}
		for (Step step : steps) {
			if (step.keys.matches(".*[UV].*")) {
				return true;
			}
		}
		return false;
	}

	int totalTicks() {
		int total = 0;
		for (Step step : steps) {
			total += step.ticks;
		}
		return total;
	}

	Input inputAt(int tick) {
		int remaining = tick;
		for (Step step : steps) {
			if (remaining < step.ticks) {
				return new Input(step, remaining == 0);
			}
			remaining -= step.ticks;
		}
		throw new IllegalStateException("tick " + tick + " is past the end of " + name);
	}
}
