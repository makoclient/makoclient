package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;
import static eu.makoclient.oracle.Reflection.method;

import java.io.DataOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.FloatBuffer;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.GameRenderer;
import org.lwjgl.BufferUtils;
import org.lwjgl.opengl.GL11;

/** Writes the picture on the framebuffer with the matrices, fog and light texture it was drawn with. */
final class ViewWriter {
	private static final int FOG_DISTANCE_MODE = 0x855A;

	private final MinecraftClient mc;
	private final GameRenderer renderer;
	private final DataOutputStream out;

	ViewWriter(MinecraftClient mc, DataOutputStream out) {
		this.mc = mc;
		this.out = out;
		renderer = mc.gameRenderer;
	}

	void view() throws IOException, ReflectiveOperationException {
		camera();
		fog();
		light(0.0F);
		pixels();
	}

	/** Writes the inputs of the light texture and its 256 finished colours. */
	void light(float flicker) throws IOException, ReflectiveOperationException {
		out.writeFloat(mc.world.method_3649(1.0F));
		out.writeFloat(mc.options.gamma);
		out.writeFloat(mc.world.dimension.getLightLevelToBrightness()[0]);
		out.writeFloat(flicker);
		for (int color : (int[]) field(GameRenderer.class, "lightmapTexturePixels").get(renderer)) {
			out.writeInt(color);
		}
	}

	void updateLightmap(long time, float flicker) throws ReflectiveOperationException {
		mc.world.setTimeOfDay(time);
		field(GameRenderer.class, "lightmapFlicker").setFloat(renderer, flicker);
		field(GameRenderer.class, "lightmapDirty").setBoolean(renderer, true);
		method(GameRenderer.class, "updateLightmap", float.class).invoke(renderer, 1.0F);
	}

	void camera() throws IOException {
		FloatBuffer matrix = BufferUtils.createFloatBuffer(16);
		for (int name : new int[] {GL11.GL_PROJECTION_MATRIX, GL11.GL_MODELVIEW_MATRIX}) {
			GL11.glGetFloat(name, matrix);
			for (int i = 0; i < 16; i++) {
				out.writeFloat(matrix.get(i));
			}
		}
		out.writeDouble(mc.player.x);
		out.writeDouble(mc.player.y);
		out.writeDouble(mc.player.z);
	}

	void fog() throws IOException {
		out.writeInt(GL11.glGetInteger(GL11.GL_FOG_MODE));
		out.writeInt(org.lwjgl.opengl.GLContext.getCapabilities().GL_NV_fog_distance ? GL11.glGetInteger(FOG_DISTANCE_MODE) : 0);
		out.writeFloat(GL11.glGetFloat(GL11.GL_FOG_START));
		out.writeFloat(GL11.glGetFloat(GL11.GL_FOG_END));
		out.writeFloat(GL11.glGetFloat(GL11.GL_FOG_DENSITY));
		FloatBuffer color = BufferUtils.createFloatBuffer(16);
		GL11.glGetFloat(GL11.GL_FOG_COLOR, color);
		for (int i = 0; i < 3; i++) {
			out.writeFloat(color.get(i));
		}
	}

	/** RGB rows, bottom row first. */
	void pixels() throws IOException {
		ByteBuffer pixels = BufferUtils.createByteBuffer(mc.width * mc.height * 3);
		GL11.glPixelStorei(GL11.GL_PACK_ALIGNMENT, 1);
		GL11.glReadPixels(0, 0, mc.width, mc.height, GL11.GL_RGB, GL11.GL_UNSIGNED_BYTE, pixels);
		byte[] bytes = new byte[pixels.capacity()];
		pixels.get(bytes);
		out.writeInt(mc.width);
		out.writeInt(mc.height);
		out.write(bytes);
	}
}
