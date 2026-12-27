package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;

import com.mojang.authlib.GameProfile;
import java.io.BufferedOutputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.Random;
import java.util.UUID;
import java.util.zip.GZIPOutputStream;
import net.minecraft.block.Block;
import net.minecraft.client.MinecraftClient;
import net.minecraft.entity.Entity;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.mob.SlimeEntity;
import net.minecraft.entity.passive.SquidEntity;
import net.minecraft.entity.player.OtherClientPlayerEntity;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.MathHelper;

/** Sends the same packets to entities that a test sends to ours, and writes where they go. See docs/block-mesh-oracle.md. */
final class MotionProbe {
	private static final int TICKS = 160;
	private static final float PARTIAL = 0.3F;
	private static final int X = 8 * 32;
	private static final int Y = 200 * 32;
	private static final int Z = 8 * 32;
	private static final int HORSE_FLAGS = 16;
	private static final int TAME_AND_SADDLED = 2 | 4;
	private static final String PLAYER = "Player";
	/** The thing below, and its rider. */
	private static final String[][] CASES = {{PLAYER}, {"Zombie"}, {"Cow"}, {"Chicken"}, {"Slime"}, {"LavaSlime"}, {"Squid"}, {"Squid", null, "wet"}, {"Ghast"}, {"Boat"},
			{"MinecartRideable"}, {"ArmorStand"}, {"Pig", PLAYER}, {"Boat", PLAYER}, {"MinecartRideable", PLAYER}, {"EntityHorse", PLAYER}, {"Spider", "Skeleton"},
			{"Chicken", "Zombie"}};

	private final MinecraftClient mc;
	private final DataOutputStream out;

	private MotionProbe(MinecraftClient mc, DataOutputStream out) {
		this.mc = mc;
		this.out = out;
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		try (DataOutputStream out = new DataOutputStream(new BufferedOutputStream(new GZIPOutputStream(new FileOutputStream(file), 1 << 16), 1 << 16))) {
			out.writeBytes("MKMOTN01");
			MotionProbe probe = new MotionProbe(mc, out);
			for (int seed = 0; seed < 3; seed++) {
				for (String[] names : CASES) {
					probe.run(names, seed);
				}
			}
			out.writeByte(0);
			RailProbe.record(mc, probe.out);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
	}

	private Entity create(String name, int id) throws ReflectiveOperationException {
		Entity entity = PLAYER.equals(name)
				? new OtherClientPlayerEntity(mc.world, new GameProfile(new UUID(0L, id), "moves"))
				: EntityType.createInstanceFromName(name, mc.world);
		if ("EntityHorse".equals(name)) {
			entity.getDataTracker().setProperty(HORSE_FLAGS, TAME_AND_SADDLED);
		}
		if (entity instanceof SquidEntity) {
			// The client draws this from the number an entity gets before the server's.
			field(SquidEntity.class, "thrustTimerSpeed").setFloat(entity, 0.2F / (new Random(2L).nextFloat() + 1.0F));
		}
		entity.setEntityId(id);
		entity.trackedX = X;
		entity.trackedY = Y;
		entity.trackedZ = Z;
		entity.updatePositionAndAngles(X / 32.0, Y / 32.0, Z / 32.0, 0.0F, 0.0F);
		if (entity instanceof LivingEntity) {
			LivingEntity living = (LivingEntity) entity;
			living.setHeadYaw(0.0F);
			living.bodyYaw = 0.0F;
		}
		return entity;
	}

	private void run(String[] names, int seed) throws IOException, ReflectiveOperationException {
		boolean wet = names.length > 2;
		water(wet);
		Random random = new Random(seed * 31L + names[0].hashCode());
		Entity lead = create(names[0], 900_001);
		Entity rider = names.length > 1 && names[1] != null ? create(names[1], 900_002) : null;
		if (rider != null) {
			rider.startRiding(lead);
		}
		out.writeByte(1);
		out.writeUTF(names[0]);
		out.writeUTF(rider == null ? "" : names[1]);
		out.writeBoolean(wet);
		out.writeInt(TICKS);
		double heading = random.nextDouble() * 6.0;
		for (int tick = 0; tick < TICKS; tick++) {
			heading += (random.nextDouble() - 0.5) * 0.8;
			packets(lead, random, heading, true);
			if (rider != null) {
				packets(rider, random, heading, false);
			}
			tick(lead);
			state(lead);
			if (rider != null) {
				state(rider);
			}
		}
		water(false);
	}

	private void water(boolean on) {
		Block block = Block.getById(on ? 9 : 0);
		for (int x = 0; x < 16; x++) {
			for (int z = 0; z < 16; z++) {
				for (int y = 194; y < 208; y++) {
					mc.world.setBlockState(new BlockPos(x, y, z), block.getDefaultState(), 2);
				}
			}
		}
	}

	/** Writes and applies what the server might send in one tick. */
	private void packets(Entity entity, Random random, double heading, boolean moves) throws IOException {
		boolean resting = random.nextInt(4) == 0;
		int what = random.nextInt(8);
		byte yaw = (byte) (int) (heading * 40.0);
		byte pitch = (byte) (random.nextInt(60) - 30);
		boolean grounded = random.nextInt(6) != 0;
		boolean silent = resting || !moves && what != 1;
		if (silent) {
			out.writeByte(0);
		} else if (what == 0) {
			int x = X + random.nextInt(64) - 32;
			int y = Y + random.nextInt(32) - 16;
			int z = Z + random.nextInt(64) - 32;
			out.writeByte(1);
			out.writeInt(x);
			out.writeInt(y);
			out.writeInt(z);
			out.writeByte(yaw);
			out.writeByte(pitch);
			teleport(entity, x, y, z, yaw, pitch);
		} else {
			boolean turns = what % 2 == 1;
			int[] by = what == 1 ? new int[3] : new int[] {back(entity.trackedX, X, random), back(entity.trackedY, Y, random) / 2, back(entity.trackedZ, Z, random)};
			out.writeByte(turns ? 3 : 2);
			for (int step : by) {
				out.writeByte(step);
			}
			if (turns) {
				out.writeByte(yaw);
				out.writeByte(pitch);
			}
			entity.trackedX += by[0];
			entity.trackedY += by[1];
			entity.trackedZ += by[2];
			entity.updateTrackedPositionAndAngles(entity.trackedX / 32.0, entity.trackedY / 32.0, entity.trackedZ / 32.0, turns ? yaw * 360 / 256.0F : entity.yaw,
					turns ? pitch * 360 / 256.0F : entity.pitch, 3, false);
		}
		out.writeBoolean(grounded);
		if (!silent) {
			entity.onGround = grounded;
		}
		boolean looks = random.nextInt(4) == 0;
		out.writeBoolean(looks);
		if (looks) {
			byte head = (byte) (yaw + random.nextInt(120) - 60);
			out.writeByte(head);
			entity.setHeadYaw(head * 360 / 256.0F);
		}
		boolean pushed = moves && random.nextInt(10) == 0;
		out.writeBoolean(pushed);
		if (pushed) {
			short[] speed = {(short) (random.nextInt(1600) - 800), (short) (random.nextInt(1600) - 800), (short) (random.nextInt(1600) - 800)};
			for (short part : speed) {
				out.writeShort(part);
			}
			entity.setVelocityClient(speed[0] / 8000.0, speed[1] / 8000.0, speed[2] / 8000.0);
		}
		int event = entity instanceof LivingEntity ? random.nextInt(30) : 30;
		out.writeByte(event);
		if (event == 0) {
			((LivingEntity) entity).swingHand();
		} else if (event == 1) {
			entity.handleStatus((byte) 2);
		} else if (event == 2 && entity instanceof SquidEntity) {
			entity.handleStatus((byte) 19);
		}
	}

	private static int back(int at, int home, Random random) {
		int step = random.nextInt(25) - 12;
		return at > home + 48 ? -Math.abs(step) : at < home - 48 ? Math.abs(step) : step;
	}

	/** What the network handler does with a teleport. */
	private static void teleport(Entity entity, int x, int y, int z, byte yaw, byte pitch) {
		entity.trackedX = x;
		entity.trackedY = y;
		entity.trackedZ = z;
		double d = x / 32.0;
		double e = y / 32.0;
		double f = z / 32.0;
		boolean far = Math.abs(entity.x - d) >= 0.03125 || Math.abs(entity.y - e) >= 0.015625 || Math.abs(entity.z - f) >= 0.03125;
		entity.updateTrackedPositionAndAngles(far ? d : entity.x, far ? e : entity.y, far ? f : entity.z, yaw * 360 / 256.0F, pitch * 360 / 256.0F, 3, true);
	}

	/** What the world does with an entity each tick. */
	private static void tick(Entity entity) {
		entity.prevTickX = entity.x;
		entity.prevTickY = entity.y;
		entity.prevTickZ = entity.z;
		entity.prevYaw = entity.yaw;
		entity.prevPitch = entity.pitch;
		entity.ticksAlive++;
		if (entity.vehicle != null) {
			entity.tickRiding();
		} else {
			entity.tick();
		}
		if (entity.rider != null) {
			tick(entity.rider);
		}
	}

	private static float turn(float from, float to) {
		return from + MathHelper.wrapDegrees(to - from) * PARTIAL;
	}

	private void state(Entity entity) throws IOException, ReflectiveOperationException {
		out.writeDouble(entity.prevTickX + (entity.x - entity.prevTickX) * PARTIAL);
		out.writeDouble(entity.prevTickY + (entity.y - entity.prevTickY) * PARTIAL);
		out.writeDouble(entity.prevTickZ + (entity.z - entity.prevTickZ) * PARTIAL);
		// The client itself spins a cart around once when its yaw passes 360 degrees.
		out.writeFloat(turn(entity.prevYaw, entity.yaw));
		out.writeFloat(entity.prevPitch + (entity.pitch - entity.prevPitch) * PARTIAL);
		out.writeBoolean(entity instanceof LivingEntity);
		if (!(entity instanceof LivingEntity)) {
			return;
		}
		LivingEntity living = (LivingEntity) entity;
		float head = turn(living.prevHeadYaw, living.headYaw);
		float body = turn(living.prevBodyYaw, living.bodyYaw);
		if (living.vehicle instanceof LivingEntity) {
			LivingEntity mount = (LivingEntity) living.vehicle;
			float twist = MathHelper.clamp(MathHelper.wrapDegrees(head - turn(mount.prevBodyYaw, mount.bodyYaw)), -85.0F, 85.0F);
			body = head - twist + (twist * twist > 2500.0F ? twist * 0.2F : 0.0F);
		}
		float amount = living.field_6748 + (living.field_6749 - living.field_6748) * PARTIAL;
		out.writeFloat(body);
		out.writeFloat(head);
		out.writeFloat(living.field_6750 - living.field_6749 * (1.0F - PARTIAL));
		out.writeFloat(Math.min(amount, 1.0F));
		out.writeFloat(living.getHandSwingProgress(PARTIAL));
		out.writeBoolean(living.hurtTime > 0);
		float[] shape = new float[3];
		if (living instanceof SlimeEntity) {
			shape[0] = ((SlimeEntity) living).stretch;
		} else if (living instanceof SquidEntity) {
			shape[0] = between(living, "prevTiltAngle", "tiltAngle");
			shape[1] = between(living, "prevRollAngle", "rollAngle");
			shape[2] = between(living, "prevTentacleAngle", "tentacleAngle");
		}
		for (float value : shape) {
			out.writeFloat(value);
		}
	}

	private static float between(Entity entity, String before, String now) throws ReflectiveOperationException {
		float from = field(SquidEntity.class, before).getFloat(entity);
		return from + (field(SquidEntity.class, now).getFloat(entity) - from) * PARTIAL;
	}
}
