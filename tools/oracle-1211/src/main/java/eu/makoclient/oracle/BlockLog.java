package eu.makoclient.oracle;

import com.google.gson.annotations.SerializedName;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.server.MinecraftServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.util.RandomSource;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.item.ItemEntity;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.gamerules.GameRules;
import net.minecraft.world.level.material.Fluid;
import net.minecraft.world.ticks.LevelTicks;
import net.minecraft.world.ticks.ScheduledTick;

/**
 * Writes down what happens to the blocks of a box on the integrated server, in the order it happens
 * (scene field `block_log`, format in the README). Everything runs on the server's thread; the hooks in
 * `mixin/BlockLog*Mixin` do nothing while no scene asks for a log.
 */
public final class BlockLog {
	static final class Spec {
		/** x0, y0, z0, x1, y1, z1. */
		int[] box;
		/** How many ticks of the server the log lasts. */
		int ticks;
		/** Also the block and shape updates that changed nothing. */
		boolean updates;
		/** The game rule while the log runs; it is 0 while the scene is set up. */
		@SerializedName("random_tick_speed")
		int randomTickSpeed;
		/** What happens right after a tick of the server, for a timing that is the same in every run. */
		List<At> at = new ArrayList<>();

		void validate(String file) {
			if (box == null || box.length != 6 || box[0] > box[3] || box[1] > box[4] || box[2] > box[5]) {
				throw new IllegalStateException(file + ": block_log needs a box [x0, y0, z0, x1, y1, z1]");
			}
			if (ticks <= 0) {
				throw new IllegalStateException(file + ": block_log needs ticks");
			}
			for (At action : at) {
				if (action.tick < 1 || action.tick >= ticks) {
					throw new IllegalStateException(file + ": block_log at needs a tick from 1 to the last but one");
				}
				if (action.randomTick != null && (action.randomTick.pos == null || action.randomTick.pos.length != 3)) {
					throw new IllegalStateException(file + ": random_tick needs pos [x, y, z]");
				}
			}
		}
	}

	static final class At {
		int tick;
		List<String> commands = new ArrayList<>();
		@SerializedName("random_tick")
		RandomTick randomTick;
	}

	/** Gives the block at `pos` this many random ticks, with a random source of its own. */
	static final class RandomTick {
		int[] pos;
		int times = 1;
		long seed;
	}

	private static final class Frame {
		private final String text;
		private int line = -1;
		private BlockPos setAt;
		private BlockState setFrom;
		private BlockState setTo;

		private Frame(String text) {
			this.text = text;
		}
	}

	/** Null while nothing is logged. */
	private static volatile ServerLevel level;
	private static volatile CountDownLatch done;
	private static Thread thread;
	private static Spec spec;
	private static int tick;
	private static int writtenTick;
	private static Integer randomTickSpeedBefore;
	private static BlockState[] cells;
	private static final List<Frame> frames = new ArrayList<>();
	private static List<String> lines = new ArrayList<>();
	private static Map<String, Object> out;

	private BlockLog() {
	}

	/** Before the blocks of a scene are placed, so that nothing grows while they settle. */
	static void prepare(MinecraftServer server, Spec wanted) {
		if (wanted == null) {
			return;
		}
		GameRules rules = server.overworld().getGameRules();
		if (randomTickSpeedBefore == null) {
			randomTickSpeedBefore = rules.get(GameRules.RANDOM_TICK_SPEED);
		}
		rules.set(GameRules.RANDOM_TICK_SPEED, 0, server);
	}

	static void start(MinecraftServer server, ServerLevel world, Spec wanted) {
		if (wanted == null) {
			return;
		}
		CountDownLatch latch = new CountDownLatch(1);
		done = latch;
		server.execute(() -> {
			thread = Thread.currentThread();
			spec = wanted;
			tick = 0;
			writtenTick = -1;
			frames.clear();
			lines = new ArrayList<>();
			cells = read(world);
			out = new LinkedHashMap<>();
			out.put("version", "1.21.11");
			out.put("box", wanted.box);
			out.put("ticks", wanted.ticks);
			out.put("updates", wanted.updates);
			out.put("random_tick_speed", wanted.randomTickSpeed);
			out.put("clock", world.getGameTime());
			out.put("start", runs(cells));
			server.overworld().getGameRules().set(GameRules.RANDOM_TICK_SPEED, wanted.randomTickSpeed, server);
			level = world;
		});
	}

	/** Waits for the last tick of the log. */
	static Map<String, Object> take() {
		try {
			if (!done.await(60, TimeUnit.SECONDS)) {
				level = null;
				throw new IllegalStateException("the block log did not end");
			}
		} catch (InterruptedException e) {
			throw new IllegalStateException(e);
		}
		return out;
	}

	private static void finish() {
		ServerLevel world = level;
		level = null;
		if (!frames.isEmpty()) {
			lines.add("! open " + frames.size());
		}
		out.put("log", lines);
		out.put("end", runs(read(world)));
		world.getServer().overworld().getGameRules().set(GameRules.RANDOM_TICK_SPEED, randomTickSpeedBefore, world.getServer());
		randomTickSpeedBefore = null;
		done.countDown();
	}

	public static boolean on(Object world) {
		return level != null && world == level && Thread.currentThread() == thread;
	}

	public static void tickStarts() {
		if (!frames.isEmpty()) {
			lines.add("! open " + frames.size());
			frames.clear();
		}
		tick++;
		open("tick", false);
	}

	private static void run(At action) {
		MinecraftServer server = level.getServer();
		for (String command : action.commands) {
			open("command " + command, true);
			server.getCommands().performPrefixedCommand(server.createCommandSourceStack(), command);
			close("");
		}
		if (action.randomTick != null) {
			RandomTick wanted = action.randomTick;
			BlockPos pos = new BlockPos(wanted.pos[0], wanted.pos[1], wanted.pos[2]);
			RandomSource random = RandomSource.create(wanted.seed);
			for (int i = 0; i < wanted.times; i++) {
				level.getBlockState(pos).randomTick(level, pos, random);
			}
		}
	}

	public static void tickEnds() {
		close("");
		BlockState[] now = read(level);
		for (int i = 0; i < now.length; i++) {
			if (now[i] != cells[i]) {
				missed(position(i), cells[i], now[i]);
			}
		}
		cells = now;
		if (tick >= spec.ticks) {
			finish();
			return;
		}
		for (At action : spec.at) {
			if (action.tick == tick) {
				run(action);
			}
		}
	}

	/** Something starts. It is written now when it is asked for, else with the first line inside it. */
	private static void open(String text, boolean now) {
		Frame frame = new Frame(text);
		frames.add(frame);
		if (now) {
			writeFrames();
		}
	}

	public static void openPart(String text) {
		open(text, false);
	}

	public static void close(String result) {
		if (frames.isEmpty()) {
			lines.add("! closed twice");
			return;
		}
		Frame frame = frames.remove(frames.size() - 1);
		if (frame.line >= 0 && !result.isEmpty()) {
			lines.set(frame.line, lines.get(frame.line) + " " + result);
		}
	}

	private static void writeFrames() {
		for (int depth = 0; depth < frames.size(); depth++) {
			Frame frame = frames.get(depth);
			if (frame.line < 0) {
				frame.line = add(depth, frame.text);
			}
		}
	}

	private static void write(String text) {
		writeFrames();
		add(frames.size(), text);
	}

	private static int add(int depth, String text) {
		return addLine(depth + " " + text);
	}

	private static int addLine(String line) {
		if (writtenTick != tick) {
			writtenTick = tick;
			lines.add("@" + tick);
		}
		lines.add(line);
		return lines.size() - 1;
	}

	private static void missed(BlockPos pos, BlockState expected, BlockState found) {
		addLine("! missed " + at(pos) + " " + name(expected) + " " + name(found));
	}

	public static void setStarts(BlockPos pos, BlockState to, int flags) {
		BlockState from = level.getBlockState(pos);
		boolean changes = from != to;
		open((changes ? "set " + at(pos) + " " + name(from) : "same " + at(pos)) + " " + name(to) + " " + flags,
				changes && inside(pos));
		Frame frame = frames.get(frames.size() - 1);
		if (changes) {
			frame.setAt = pos.immutable();
			frame.setFrom = from;
			frame.setTo = to;
			keep(pos, to);
		}
	}

	public static void setEnds(boolean set) {
		Frame frame = frames.isEmpty() ? null : frames.get(frames.size() - 1);
		if (!set && frame != null && frame.setTo != null) {
			close("refused");
			BlockState now = level.getBlockState(frame.setAt);
			if (now != frame.setFrom && inside(frame.setAt)) {
				missed(frame.setAt, frame.setFrom, now);
			}
			keep(frame.setAt, now);
		} else {
			close("");
		}
	}

	/** The chunk takes a block: nothing new inside `setStarts`, else a change that went past it. */
	public static void chunkSet(BlockPos pos, BlockState to, int third) {
		Frame frame = frames.isEmpty() ? null : frames.get(frames.size() - 1);
		if (frame != null && frame.setTo == to && pos.equals(frame.setAt)) {
			return;
		}
		BlockState from = level.getBlockState(pos);
		if (from != to && inside(pos)) {
			write("chunk " + at(pos) + " " + name(from) + " " + name(to) + " " + third);
			keep(pos, to);
		}
	}

	public static void asked(LevelTicks<?> ticks, ScheduledTick<?> asked) {
		if (!on(level) || ticks != level.getBlockTicks() && ticks != level.getFluidTicks() || !inside(asked.pos())) {
			return;
		}
		boolean waits = asked.type() instanceof Fluid fluid ? level.getFluidTicks().hasScheduledTick(asked.pos(), fluid)
				: level.getBlockTicks().hasScheduledTick(asked.pos(), (Block) asked.type());
		write((asked.type() instanceof Fluid ? "ask_fluid " : "ask ") + at(asked.pos()) + " " + typeName(asked.type()) + " "
				+ (asked.triggerTick() - level.getGameTime()) + " " + asked.priority().name().toLowerCase(Locale.ROOT)
				+ (waits ? " waits" : ""));
	}

	public static void runStarts(String kind, BlockPos pos, Object type) {
		open(kind + " " + at(pos) + " " + typeName(type), inside(pos));
	}

	public static void eventAsked(BlockPos pos, Block block, int a, int b) {
		if (inside(pos)) {
			write("ask_event " + at(pos) + " " + typeName(block) + " " + a + " " + b);
		}
	}

	public static void eventStarts(BlockPos pos, Block block, int a, int b) {
		open("event " + at(pos) + " " + typeName(block) + " " + a + " " + b, inside(pos));
	}

	public static void updateStarts(BlockPos pos, Block from) {
		open("update " + at(pos) + " " + typeName(from), spec.updates && inside(pos));
	}

	public static void shapeStarts(BlockPos pos, Direction side) {
		open("shape " + at(pos) + " " + side.getName(), spec.updates && inside(pos));
	}

	public static void shapeEnds(BlockState before, BlockState after) {
		close(before == after ? "" : name(after));
	}

	public static void spawned(Entity entity) {
		BlockPos pos = BlockPos.containing(entity.getX(), entity.getY(), entity.getZ());
		if (inside(pos)) {
			String held = entity instanceof ItemEntity item
					? " " + plain(BuiltInRegistries.ITEM.getKey(item.getItem().getItem()).toString()) + " " + item.getItem().getCount() : "";
			write("spawn " + at(pos) + " " + entityName(entity) + held);
		}
	}

	public static void levelEvent(int type, BlockPos pos, int data) {
		if (inside(pos)) {
			write("level_event " + at(pos) + " " + type + " " + data);
		}
	}

	public static String entityName(Entity entity) {
		return plain(BuiltInRegistries.ENTITY_TYPE.getKey(entity.getType()).toString());
	}

	private static String typeName(Object type) {
		return plain((type instanceof Fluid fluid ? BuiltInRegistries.FLUID.getKey(fluid)
				: BuiltInRegistries.BLOCK.getKey((Block) type)).toString());
	}

	private static String name(BlockState state) {
		return plain(Oracle.stateId(state));
	}

	private static String plain(String id) {
		return id.startsWith("minecraft:") ? id.substring("minecraft:".length()) : id;
	}

	private static String at(BlockPos pos) {
		return pos.getX() + " " + pos.getY() + " " + pos.getZ();
	}

	private static boolean inside(BlockPos pos) {
		int[] box = spec.box;
		return pos.getX() >= box[0] && pos.getX() <= box[3] && pos.getY() >= box[1] && pos.getY() <= box[4]
				&& pos.getZ() >= box[2] && pos.getZ() <= box[5];
	}

	private static void keep(BlockPos pos, BlockState state) {
		if (inside(pos)) {
			int[] box = spec.box;
			cells[((pos.getY() - box[1]) * (box[5] - box[2] + 1) + pos.getZ() - box[2]) * (box[3] - box[0] + 1)
					+ pos.getX() - box[0]] = state;
		}
	}

	private static BlockPos position(int index) {
		int[] box = spec.box;
		int wide = box[3] - box[0] + 1;
		int deep = box[5] - box[2] + 1;
		return new BlockPos(box[0] + index % wide, box[1] + index / wide / deep, box[2] + index / wide % deep);
	}

	private static BlockState[] read(ServerLevel world) {
		int[] box = spec.box;
		BlockState[] read = new BlockState[(box[3] - box[0] + 1) * (box[4] - box[1] + 1) * (box[5] - box[2] + 1)];
		for (int i = 0; i < read.length; i++) {
			read[i] = world.getBlockState(position(i));
		}
		return read;
	}

	/** Every state but air with its cells, as `x y z` or `x0..x1 y z`. */
	private static Map<String, List<String>> runs(BlockState[] read) {
		Map<String, List<String>> found = new TreeMap<>();
		int wide = spec.box[3] - spec.box[0] + 1;
		for (int i = 0; i < read.length; i++) {
			int first = i;
			while (i + 1 < read.length && (i + 1) % wide != 0 && read[i + 1] == read[first]) {
				i++;
			}
			String name = name(read[first]);
			if (!name.equals("air")) {
				BlockPos from = position(first);
				found.computeIfAbsent(name, k -> new ArrayList<>())
						.add(from.getX() + (i > first ? ".." + position(i).getX() : "") + " " + from.getY() + " " + from.getZ());
			}
		}
		return found;
	}
}
