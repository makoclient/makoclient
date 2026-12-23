package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;
import static eu.makoclient.oracle.Reflection.method;

import io.netty.buffer.Unpooled;
import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import java.util.Map;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.entity.EntityRenderDispatcher;
import net.minecraft.client.render.entity.LivingEntityRenderer;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.mob.CreeperEntity;
import net.minecraft.entity.passive.HorseBaseEntity;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.nbt.NbtCompound;
import net.minecraft.nbt.NbtException;
import net.minecraft.nbt.StringNbtReader;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.math.BlockPos;

/**
 * Draws every mob of {@link MobCases} on its own through the client's entity renderers and records the pixels, the
 * metadata a server would send and the pose. See docs/block-mesh-oracle.md.
 */
final class MobProbe {
	private static final double X = 8.5;
	private static final double Y = 200.0;
	private static final double Z = 8.5;
	private static final float[][] ANGLES = {{30.0F, 25.0F}, {195.0F, -20.0F}};
	private static final int AGE = 36;
	private static final int HORSE_ARMOUR = 22;

	private final MinecraftClient mc;
	private final DataOutputStream out;
	private final Easel easel;

	private MobProbe(MinecraftClient mc, DataOutputStream out, Easel easel) {
		this.mc = mc;
		this.out = out;
		this.easel = easel;
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		Easel.record(mc, file, "MKMOBS02", (out, easel) -> {
			MobProbe probe = new MobProbe(mc, out, easel);
			for (MobCases.Case mob : MobCases.all()) {
				probe.draw(mob);
			}
		});
	}

	private void draw(MobCases.Case mob) throws IOException, ReflectiveOperationException, NbtException {
		LivingEntity entity = create(mob);
		Map<String, float[]> values = MobPoses.apply(entity, mob.pose);
		out.writeByte(1);
		out.writeUTF(mob.name);
		out.writeInt(EntityType.getIdByEntity(entity));
		out.writeInt(mc.world.getLight(new BlockPos(X, Y, Z), 0));
		PacketByteBuf metadata = new PacketByteBuf(Unpooled.buffer());
		entity.getDataTracker().write(metadata);
		out.writeInt(metadata.readableBytes());
		out.write(metadata.array(), 0, metadata.readableBytes());
		for (int item : mob.equipment) {
			out.writeInt(item);
		}
		pose(entity);
		own(entity, values);
		for (float[] angle : ANGLES) {
			view(entity, angle[0], angle[1]);
		}
	}

	private LivingEntity create(MobCases.Case mob) throws NbtException, ReflectiveOperationException {
		LivingEntity entity = (LivingEntity) EntityType.createInstanceFromName(mob.kind, mc.world);
		NbtCompound nbt = new NbtCompound();
		entity.writePlayerData(nbt);
		nbt.copyFrom(StringNbtReader.parse(mob.nbt));
		entity.fromNbt(nbt);
		for (int slot = 0; slot < mob.equipment.length; slot++) {
			if (mob.equipment[slot] != 0) {
				entity.setArmorSlot(slot, new ItemStack(Item.byRawId(mob.equipment[slot])));
			}
		}
		if (entity instanceof HorseBaseEntity) {
			((HorseBaseEntity) entity).setSaddled(mob.saddled);
			entity.getDataTracker().setProperty(HORSE_ARMOUR, mob.horseArmour);
			field(HorseBaseEntity.class, "field_6895").set(entity, null);
		}
		entity.refreshPositionAndAngles(X, Y, Z, 0.0F, 0.0F);
		entity.prevTickX = X;
		entity.prevTickY = Y;
		entity.prevTickZ = Z;
		entity.onGround = true;
		entity.ticksAlive = AGE;
		entity.bodyYaw = mob.walking ? 35.0F : 0.0F;
		entity.headYaw = mob.walking ? 70.0F : 0.0F;
		entity.pitch = mob.walking ? 20.0F : 0.0F;
		entity.field_6749 = mob.walking ? 0.7F : 0.0F;
		entity.field_6750 = mob.walking ? 3.7F : 0.0F;
		entity.handSwingProgress = mob.swing;
		entity.hurtTime = mob.hurt ? 5 : 0;
		entity.deathTime = mob.deathTime;
		entity.prevBodyYaw = entity.bodyYaw;
		entity.prevHeadYaw = entity.headYaw;
		entity.prevPitch = entity.pitch;
		entity.field_6748 = entity.field_6749;
		entity.lastHandSwingProgress = entity.handSwingProgress;
		return entity;
	}

	/** The values our animator would have, all at the end of a tick. */
	private void pose(LivingEntity entity) throws IOException, ReflectiveOperationException {
		Object renderer = mc.getEntityRenderManager().getRenderer(entity);
		out.writeFloat(entity.bodyYaw);
		out.writeFloat(entity.headYaw - entity.bodyYaw);
		out.writeFloat(entity.pitch);
		out.writeFloat(entity.field_6750);
		out.writeFloat(entity.field_6749);
		out.writeFloat(entity.ticksAlive + 1.0F);
		out.writeFloat(entity.handSwingProgress);
		out.writeBoolean(entity.hurtTime > 0 || entity.deathTime > 0);
		out.writeInt(entity.deathTime);
		out.writeFloat(entity instanceof CreeperEntity ? ((CreeperEntity) entity).getClientFuseTime(1.0F) : 0.0F);
		// What the model gets as its age, which for a chicken is the angle of its wings.
		out.writeFloat((Float) method(LivingEntityRenderer.class, "method_5783", LivingEntity.class, float.class).invoke(renderer, entity, 1.0F));
	}

	private void own(LivingEntity entity, Map<String, float[]> values) throws IOException {
		out.writeInt(entity.getEntityId());
		out.writeInt(values.size());
		for (Map.Entry<String, float[]> value : values.entrySet()) {
			out.writeUTF(value.getKey());
			out.writeInt(value.getValue().length);
			for (float part : value.getValue()) {
				out.writeFloat(part);
			}
		}
	}

	private void view(LivingEntity entity, float yaw, float pitch) throws IOException, ReflectiveOperationException {
		double[] centre = {X, Y + entity.height * 0.5, Z};
		easel.begin(centre, 1.6 + Math.max(entity.width, entity.height) * 1.5, yaw, pitch);
		EntityRenderDispatcher dispatcher = mc.getEntityRenderManager();
		dispatcher.updateCamera(mc.world, mc.textRenderer, mc.player, null, mc.options, 1.0F);
		dispatcher.updateCamera(mc.player.x, mc.player.y, mc.player.z);
		easel.smallTextures(false);
		dispatcher.renderEntity(entity, 1.0F);
		easel.smallTextures(true);
		easel.finish();
	}
}
