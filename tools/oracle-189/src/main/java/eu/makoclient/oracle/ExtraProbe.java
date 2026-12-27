package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;

import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.entity.EntityRenderDispatcher;
import net.minecraft.entity.Entity;
import net.minecraft.entity.LightningBoltEntity;
import net.minecraft.entity.decoration.LeashKnotEntity;
import net.minecraft.entity.mob.MobEntity;
import net.minecraft.entity.passive.CowEntity;
import net.minecraft.entity.passive.PigEntity;
import net.minecraft.util.math.BlockPos;

/** Draws lightning and leashes. See docs/block-mesh-oracle.md. */
final class ExtraProbe {
	private static final double X = 8.5;
	private static final double Y = 200.0;
	private static final double Z = 8.5;
	private static final float[][] ANGLES = {{30.0F, 25.0F}, {195.0F, -10.0F}};
	private static final long[] SEEDS = {1L, 987654321L, -5L};
	/** Place of a holder from the mob, yaw and pitch. */
	private static final float[][] HOLDERS = {{3.0F, 0.0F, 1.0F, 0.0F, 0.0F}, {-2.0F, 1.5F, 3.0F, 130.0F, 35.0F}, {0.0F, -1.0F, -4.0F, -70.0F, -50.0F}};

	private final MinecraftClient mc;
	private final DataOutputStream out;
	private final Easel easel;

	private ExtraProbe(MinecraftClient mc, DataOutputStream out, Easel easel) {
		this.mc = mc;
		this.out = out;
		this.easel = easel;
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		boolean shadows = mc.options.entityShadows;
		mc.options.entityShadows = false;
		try {
			Easel.record(mc, file, "MKEXTR01", (out, easel) -> new ExtraProbe(mc, out, easel).all());
		} finally {
			mc.options.entityShadows = shadows;
		}
	}

	private void all() throws IOException, ReflectiveOperationException {
		for (long seed : SEEDS) {
			LightningBoltEntity bolt = new LightningBoltEntity(mc.world, X, Y, Z);
			field(LightningBoltEntity.class, "seed").setLong(bolt, seed);
			head("lightning" + seed, bolt, 0);
			out.writeLong(seed);
			views(bolt, 6.0, 14.0);
		}
		for (int i = 0; i < HOLDERS.length; i++) {
			float[] holder = HOLDERS[i];
			CowEntity cow = new CowEntity(mc.world);
			place(cow, X + holder[0], Y + holder[1], Z + holder[2], holder[3], holder[4]);
			leash("leash-cow" + i, cow, false);
		}
		LeashKnotEntity knot = new LeashKnotEntity(mc.world, new BlockPos(X + 3.0, Y, Z + 2.0));
		leash("leash-knot", knot, true);
	}

	private void leash(String name, Entity holder, boolean hung) throws IOException, ReflectiveOperationException {
		PigEntity pig = new PigEntity(mc.world);
		place(pig, X, Y, Z, 40.0F, 0.0F);
		pig.bodyYaw = 40.0F;
		pig.prevBodyYaw = 40.0F;
		pig.headYaw = 40.0F;
		pig.prevHeadYaw = 40.0F;
		field(MobEntity.class, "leashOwner").set(pig, holder);
		field(MobEntity.class, "leashed").setBoolean(pig, true);
		head(name, pig, 1);
		out.writeFloat(pig.width);
		out.writeFloat(pig.height);
		out.writeFloat(pig.bodyYaw);
		out.writeDouble(holder.x);
		out.writeDouble(holder.y);
		out.writeDouble(holder.z);
		out.writeFloat(holder.getEyeHeight());
		out.writeFloat(holder.yaw);
		out.writeFloat(holder.pitch);
		out.writeBoolean(hung);
		views(pig, 0.8, 5.0);
	}

	private static void place(Entity entity, double x, double y, double z, float yaw, float pitch) {
		entity.refreshPositionAndAngles(x, y, z, yaw, pitch);
		entity.prevYaw = yaw;
		entity.prevPitch = pitch;
		entity.prevTickX = x;
		entity.prevTickY = y;
		entity.prevTickZ = z;
	}

	private void head(String name, Entity entity, int kind) throws IOException {
		out.writeByte(1);
		out.writeUTF(name);
		out.writeInt(kind);
		out.writeInt(entity.getLightmapCoordinates(1.0F));
		out.writeDouble(entity.x);
		out.writeDouble(entity.y);
		out.writeDouble(entity.z);
	}

	private void views(Entity entity, double height, double distance) throws IOException, ReflectiveOperationException {
		for (float[] angle : ANGLES) {
			easel.begin(new double[] {X, Y + height, Z}, distance, angle[0], angle[1]);
			EntityRenderDispatcher dispatcher = mc.getEntityRenderManager();
			dispatcher.updateCamera(mc.world, mc.textRenderer, mc.player, null, mc.options, 1.0F);
			dispatcher.updateCamera(mc.player.x, mc.player.y, mc.player.z);
			dispatcher.renderEntity(entity, 1.0F);
			easel.finish();
		}
	}
}
