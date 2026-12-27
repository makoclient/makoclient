package eu.makoclient.oracle;

import io.netty.buffer.Unpooled;
import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import java.io.PrintWriter;
import java.util.Map;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.entity.EntityRenderDispatcher;
import net.minecraft.client.texture.Sprite;
import net.minecraft.client.texture.SpriteAtlasTexture;
import net.minecraft.entity.Entity;
import net.minecraft.entity.decoration.AbstractDecorationEntity;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.math.BlockPos;

/** Draws every entity of {@link ObjectCases} on its own and records what a server would send. See docs/block-mesh-oracle.md. */
final class ObjectProbe {
	private static final float[][] ANGLES = {{30.0F, 25.0F}, {195.0F, -20.0F}};

	private final MinecraftClient mc;
	private final DataOutputStream out;
	private final Easel easel;

	private ObjectProbe(MinecraftClient mc, DataOutputStream out, Easel easel) {
		this.mc = mc;
		this.out = out;
		this.easel = easel;
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		Easel.record(mc, file, "MKOBJS01", (out, easel) -> {
			ObjectProbe probe = new ObjectProbe(mc, out, easel);
			for (ObjectCases.Case object : ObjectCases.all(mc.world)) {
				probe.draw(object);
			}
		});
	}

	/** Where every texture sits in the atlas of the client, which the shine of enchanted items depends on. */
	static void recordAtlas(MinecraftClient mc, File file) throws IOException, ReflectiveOperationException {
		Map<?, ?> sprites = (Map<?, ?>) Reflection.field(SpriteAtlasTexture.class, "sprites").get(mc.getSpriteAtlasTexture());
		try (PrintWriter out = new PrintWriter(file, "UTF-8")) {
			for (Object value : sprites.values()) {
				Sprite sprite = (Sprite) value;
				out.println(sprite.getName() + " " + sprite.getX() + " " + sprite.getY() + " " + sprite.getWidth());
			}
		}
	}

	private void draw(ObjectCases.Case object) throws IOException, ReflectiveOperationException {
		Entity entity = object.entity;
		if (!(entity instanceof AbstractDecorationEntity)) {
			entity.refreshPositionAndAngles(ObjectCases.X, ObjectCases.Y, ObjectCases.Z, entity.yaw, entity.pitch);
		}
		settle(entity);
		out.writeByte(1);
		out.writeUTF(object.name);
		out.writeInt(object.kind);
		out.writeInt(object.data);
		out.writeUTF(object.title);
		BlockPos hung = entity instanceof AbstractDecorationEntity ? ((AbstractDecorationEntity) entity).getTilePos() : null;
		out.writeDouble(hung == null ? entity.x : hung.getX());
		out.writeDouble(hung == null ? entity.y : hung.getY());
		out.writeDouble(hung == null ? entity.z : hung.getZ());
		out.writeFloat(entity.yaw);
		out.writeFloat(entity.pitch);
		out.writeInt(entity.getEntityId());
		out.writeInt(entity.getLightmapCoordinates(1.0F));
		PacketByteBuf metadata = new PacketByteBuf(Unpooled.buffer());
		entity.getDataTracker().write(metadata);
		out.writeInt(metadata.readableBytes());
		out.write(metadata.array(), 0, metadata.readableBytes());
		out.writeInt(object.values.size());
		for (Map.Entry<String, Float> value : object.values.entrySet()) {
			out.writeUTF(value.getKey());
			out.writeFloat(value.getValue());
		}
		for (float[] angle : ANGLES) {
			view(entity, angle[0], angle[1]);
		}
	}

	private static void settle(Entity entity) {
		entity.ticksAlive = 1;
		entity.prevTickX = entity.x;
		entity.prevTickY = entity.y;
		entity.prevTickZ = entity.z;
		entity.prevYaw = entity.yaw;
		entity.prevPitch = entity.pitch;
	}

	private void view(Entity entity, float yaw, float pitch) throws IOException, ReflectiveOperationException {
		double[] centre = {entity.x, (entity.getBoundingBox().minY + entity.getBoundingBox().maxY) * 0.5, entity.z};
		easel.begin(centre, 1.307 + Math.max(entity.width, entity.height) * 1.6, yaw, pitch);
		EntityRenderDispatcher dispatcher = mc.getEntityRenderManager();
		dispatcher.updateCamera(mc.world, mc.textRenderer, mc.player, null, mc.options, 1.0F);
		dispatcher.updateCamera(mc.player.x, mc.player.y, mc.player.z);
		easel.smallTextures(false);
		dispatcher.renderEntity(entity, 1.0F);
		easel.smallTextures(true);
		easel.finish();
	}
}
