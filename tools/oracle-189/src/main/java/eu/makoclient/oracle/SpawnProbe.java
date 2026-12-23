package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;

import java.io.BufferedOutputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.lang.reflect.Proxy;
import java.util.Random;
import java.util.zip.GZIPOutputStream;
import net.minecraft.block.Block;
import net.minecraft.block.BlockState;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.sound.SoundInstance;
import net.minecraft.entity.Entity;
import net.minecraft.entity.LivingEntity;
import net.minecraft.util.math.BlockPos;
import net.minecraft.world.World;
import net.minecraft.world.WorldEventListener;

/** Writes which particles blocks and entities ask for with known random numbers. See docs/block-mesh-oracle.md. */
public final class SpawnProbe {
	static final BlockPos AT = new BlockPos(8, 200, 8);
	private static final int[] SOURCES = {8, 9, 10, 11, 18, 161, 19, 50, 51, 55, 62, 74, 76, 90, 94, 110, 116, 117, 119, 130};
	/** Blocks that matter to more than one source. */
	private static final int[] COMMON = {0, 0, 0, 1, 5, 9, 11, 20, 35, 44, 47, 47, 53, 78, 90, 106, 154};
	private static final int LAST_BLOCK = 197;
	private static final int SCENES = 40;
	private static final int RUNS = 12;

	private final World world;
	private final DataOutputStream out;
	private final ByteArrayOutputStream bytes = new ByteArrayOutputStream();
	private final DataOutputStream spawns = new DataOutputStream(bytes);
	private final ByteArrayOutputStream heardBytes = new ByteArrayOutputStream();
	private final DataOutputStream heard = new DataOutputStream(heardBytes);
	private static SpawnProbe active;
	private int count;
	private int sounds;
	private boolean direct;
	private Entity watched;
	private double[] body;

	private SpawnProbe(World world, DataOutputStream out) {
		this.world = world;
		this.out = out;
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		try (DataOutputStream out = new DataOutputStream(new BufferedOutputStream(new GZIPOutputStream(new FileOutputStream(file), 1 << 16), 1 << 16))) {
			out.writeBytes("MKSPWN02");
			SpawnProbe probe = new SpawnProbe(mc.world, out);
			WorldEventListener listener = probe.listener();
			mc.world.addListener(listener);
			active = probe;
			mc.world.setRainGradient(1.0F);
			try {
				probe.blocks();
				new SpawnCases(mc, probe).run();
			} finally {
				active = null;
				mc.world.setRainGradient(0.0F);
				mc.world.removeListener(listener);
			}
			out.writeByte(0);
			probe.traits();
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
	}

	private WorldEventListener listener() {
		return (WorldEventListener) Proxy.newProxyInstance(SpawnProbe.class.getClassLoader(), new Class<?>[] {WorldEventListener.class}, (proxy, method, args) -> {
			if (method.getName().equals("equals")) {
				return proxy == args[0];
			}
			if (method.getName().equals("addParticle")) {
				add(args);
			}
			return null;
		});
	}

	private void add(Object[] args) {
		watch();
		count++;
		try {
			spawns.writeInt((Integer) args[0]);
			for (int i = 2; i < 8; i++) {
				spawns.writeDouble((Double) args[i]);
			}
			int[] data = (int[]) args[8];
			spawns.writeInt(data.length == 0 || direct ? 0 : data[0]);
		} catch (IOException e) {
			throw new UncheckedIOException(e);
		}
	}

	private void watch() {
		if (body == null && watched != null) {
			body = body(watched);
		}
	}

	/** World events skip the listeners and go straight to the particle manager. */
	public static void particle(int id, double x, double y, double z, double vx, double vy, double vz) {
		if (active != null && active.direct) {
			active.add(new Object[] {id, true, x, y, z, vx, vy, vz, new int[0]});
		}
	}

	public static void sound(SoundInstance sound) {
		if (active == null) {
			return;
		}
		active.watch();
		active.sounds++;
		try {
			active.heard.writeUTF(sound.getIdentifier().getPath());
			for (float value : new float[] {sound.getX(), sound.getY(), sound.getZ(), sound.getVolume(), sound.getPitch()}) {
				active.heard.writeFloat(value);
			}
		} catch (IOException e) {
			throw new UncheckedIOException(e);
		}
	}

	private static double[] body(Entity entity) {
		double turn = entity instanceof LivingEntity ? ((LivingEntity) entity).bodyYaw : 0.0;
		return new double[] {entity.x, entity.y, entity.z, entity.velocityX, entity.velocityY, entity.velocityZ, entity.width, entity.height, entity.yaw, entity.pitch, turn};
	}

	private void flush() throws IOException {
		out.writeInt(count);
		spawns.flush();
		out.write(bytes.toByteArray());
		out.writeInt(sounds);
		heard.flush();
		out.write(heardBytes.toByteArray());
		reset();
	}

	private void reset() {
		bytes.reset();
		heardBytes.reset();
		count = 0;
		sounds = 0;
	}

	private void blocks() throws IOException {
		Random random = new Random(5L);
		for (int source : SOURCES) {
			for (int scene = 0; scene < SCENES; scene++) {
				surround(random);
				Block block = Block.getById(source);
				BlockState state = state(block, random.nextInt(16));
				world.setBlockState(AT, state, 2);
				out.writeByte(1);
				for (int x = -2; x <= 2; x++) {
					for (int y = -2; y <= 1; y++) {
						for (int z = -2; z <= 2; z++) {
							BlockState there = world.getBlockState(AT.add(x, y, z));
							out.writeShort(Block.getIdByBlock(there.getBlock()) << 4 | there.getBlock().getData(there));
						}
					}
				}
				out.writeBoolean(world.hasRain(AT.up()));
				out.writeInt(RUNS);
				for (int run = 0; run < RUNS; run++) {
					long seed = random.nextLong();
					out.writeLong(seed);
					world.random.setSeed(seed);
					block.randomDisplayTick(world, AT, state, new Random(seed));
					flush();
				}
			}
		}
		fill(0);
	}

	private static BlockState state(Block block, int data) {
		try {
			return block.stateFromData(data);
		} catch (IllegalArgumentException e) {
			return block.getDefaultState();
		}
	}

	/** What the sources ask about each block: whether it has a top to stand on, and whether it stops water. */
	private void traits() throws IOException {
		for (int id = 0; id <= LAST_BLOCK; id++) {
			Block block = Block.getById(id);
			out.writeByte(block.getMaterial().blocksMovement() ? 1 : 0);
			for (int data = 0; data < 16; data++) {
				BlockState state = state(block, data);
				world.setBlockState(AT, state, 2);
				out.writeByte(block.getData(state));
				out.writeByte(World.isOpaque(world, AT) ? 1 : 0);
			}
		}
		world.setBlockState(AT, Block.getById(0).getDefaultState(), 2);
	}

	private void surround(Random random) {
		for (int x = -2; x <= 2; x++) {
			for (int y = -2; y <= 1; y++) {
				for (int z = -2; z <= 2; z++) {
					int id = random.nextInt(3) == 0 ? random.nextInt(LAST_BLOCK + 1) : COMMON[random.nextInt(COMMON.length)];
					world.setBlockState(AT.add(x, y, z), state(Block.getById(id), random.nextInt(16)), 2);
				}
			}
		}
	}

	/** Fills the place where the entities are with one block. */
	void fill(int id) {
		for (int x = -7; x <= 7; x++) {
			for (int y = -4; y <= 6; y++) {
				for (int z = -7; z <= 7; z++) {
					world.setBlockState(AT.add(x, y, z), Block.getById(id).getDefaultState(), 2);
				}
			}
		}
	}

	void floor(int id) {
		for (int x = -7; x <= 7; x++) {
			for (int z = -7; z <= 7; z++) {
				world.setBlockState(AT.add(x, -1, z), Block.getById(id).getDefaultState(), 2);
			}
		}
	}

	/** Ticks an entity once and writes it as it was when it gave off its first particle. */
	void tick(String name, Entity entity, long seed, double... extra) throws IOException, ReflectiveOperationException {
		((Random) field(Entity.class, "random").get(entity)).setSeed(seed);
		world.random.setSeed(seed);
		watched = entity;
		body = null;
		reset();
		entity.tick();
		watched = null;
		write(name, entity, seed, extra);
	}

	/** Writes what something other than an entity gives off. */
	void event(String name, long seed, Runnable event, double... extra) throws IOException {
		world.random.setSeed(seed);
		reset();
		event.run();
		write(name, null, seed, extra);
	}

	/** Like {@link #event} for what a world event makes, which must not pass a listener too. */
	void worldEvent(String name, long seed, int id, int data) throws IOException {
		MinecraftClient mc = MinecraftClient.getInstance();
		Entity eye = mc.getCameraEntity();
		double[] was = {eye.x, eye.y, eye.z};
		int amount = mc.options.particle;
		eye.updatePosition(AT.getX(), AT.getY(), AT.getZ());
		mc.options.particle = 0;
		direct = true;
		event(name, seed, () -> mc.worldRenderer.processWorldEvent(null, id, AT, data), data);
		direct = false;
		mc.options.particle = amount;
		eye.updatePosition(was[0], was[1], was[2]);
	}

	private void write(String name, Entity entity, long seed, double[] extra) throws IOException {
		double[] was = entity == null ? new double[11] : body == null ? body(entity) : body;
		out.writeByte(2);
		out.writeUTF(name);
		out.writeLong(seed);
		for (double value : was) {
			out.writeDouble(value);
		}
		out.writeInt(extra.length);
		for (double value : extra) {
			out.writeDouble(value);
		}
		flush();
	}
}
