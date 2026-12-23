package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.method;

import com.mojang.blaze3d.platform.GlStateManager;
import java.io.BufferedOutputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.util.zip.GZIPOutputStream;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.DiffuseLighting;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.client.texture.AbstractTexture;
import net.minecraft.client.texture.Sprite;
import net.minecraft.client.texture.SpriteAtlasTexture;
import net.minecraft.client.texture.TextureUtil;
import net.minecraft.nbt.NbtException;
import org.lwjgl.opengl.GL11;

/** Points the camera at one object in daylight, without the world around it, and writes the picture. */
public final class Easel {
	private static final int SIZE = 256;
	private static final float EYE = 1.62F;
	private static final long NOON = 6000L;
	/** The time in milliseconds that the shine of enchanted things shows in pictures. */
	private static final long STOPPED = 1234L;
	private static boolean stopped;

	interface Work {
		void run(DataOutputStream out, Easel easel) throws IOException, ReflectiveOperationException, NbtException;
	}

	private final MinecraftClient mc;
	private final GameRenderer renderer;
	private final ViewWriter writer;

	private Easel(MinecraftClient mc, DataOutputStream out) {
		this.mc = mc;
		renderer = mc.gameRenderer;
		writer = new ViewWriter(mc, out);
	}

	/** Runs {@code work} with a small picture size and closes its records with a zero. */
	static void record(MinecraftClient mc, File file, String magic, Work work) throws IOException {
		int width = mc.width;
		int height = mc.height;
		mc.width = SIZE;
		mc.height = SIZE;
		mc.options.viewDistance = 4;
		try (DataOutputStream out = new DataOutputStream(new BufferedOutputStream(new GZIPOutputStream(new FileOutputStream(file), 1 << 16), 1 << 16))) {
			out.writeBytes(magic);
			Easel easel = new Easel(mc, out);
			mc.getFramebuffer().bind(true);
			easel.writer.updateLightmap(NOON, 0.0F);
			stopped = true;
			easel.resetClock();
			work.run(out, easel);
			out.writeByte(0);
		} catch (ReflectiveOperationException | NbtException e) {
			throw new IllegalStateException(e);
		} finally {
			stopped = false;
			mc.width = width;
			mc.height = height;
		}
	}

	/** The time that the client has to see instead of the real one, or -1. */
	public static long stoppedTime() {
		return stopped ? STOPPED : -1L;
	}

	/** Clocks show noon, and blocks that move their first picture. */
	private void resetClock() throws ReflectiveOperationException {
		SpriteAtlasTexture atlas = mc.getSpriteAtlasTexture();
		mc.getTextureManager().bindTexture(SpriteAtlasTexture.BLOCK_ATLAS_TEX);
		for (String name : new String[] {"items/clock", "blocks/prismarine_rough", "blocks/sea_lantern"}) {
			Sprite sprite = atlas.getSprite("minecraft:" + name);
			TextureUtil.method_7027(sprite.method_5831(0), sprite.getWidth(), sprite.getHeight(), sprite.getX(), sprite.getY(), false, false);
		}
	}

	/** Clears the picture and sets the state in which the client draws entities. */
	void begin(double[] target, double distance, float yaw, float pitch) throws ReflectiveOperationException {
		double flat = Math.cos(Math.toRadians(pitch)) * distance;
		double x = target[0] + Math.sin(Math.toRadians(yaw)) * flat;
		double y = target[1] + Math.sin(Math.toRadians(pitch)) * distance;
		double z = target[2] - Math.cos(Math.toRadians(yaw)) * flat;
		mc.player.refreshPositionAndAngles(x, y - EYE, z, yaw, pitch);
		mc.player.prevTickX = mc.player.x;
		mc.player.prevTickY = mc.player.y;
		mc.player.prevTickZ = mc.player.z;
		GlStateManager.enableDepthTest();
		GlStateManager.enableCull();
		GlStateManager.viewport(0, 0, SIZE, SIZE);
		method(GameRenderer.class, "updateFog", float.class).invoke(renderer, 1.0F);
		GlStateManager.clear(GL11.GL_COLOR_BUFFER_BIT | GL11.GL_DEPTH_BUFFER_BIT);
		method(GameRenderer.class, "setupCamera", float.class, int.class).invoke(renderer, 1.0F, 2);
		method(GameRenderer.class, "renderFog", int.class, float.class).invoke(renderer, 0, 1.0F);
		GlStateManager.shadeModel(GL11.GL_FLAT);
		GlStateManager.enableAlphaTest();
		GlStateManager.alphaFunc(GL11.GL_GREATER, 0.1F);
		GlStateManager.disableBlend();
		renderer.enableLightmap();
		DiffuseLighting.enableNormally();
	}

	/** Our entities are drawn without mipmaps, so blocks and items that they show are compared without them. */
	void smallTextures(boolean on) {
		mc.getTextureManager().bindTexture(SpriteAtlasTexture.BLOCK_ATLAS_TEX);
		((AbstractTexture) mc.getTextureManager().getTexture(SpriteAtlasTexture.BLOCK_ATLAS_TEX)).setFilter(false, on);
	}

	void finish() throws IOException, ReflectiveOperationException {
		DiffuseLighting.disable();
		renderer.disableLightmap();
		writer.view();
	}
}
