package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;
import static eu.makoclient.oracle.Reflection.method;

import com.mojang.blaze3d.platform.GlStateManager;
import java.io.BufferedOutputStream;
import java.io.Closeable;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.lang.reflect.Method;
import java.util.List;
import java.util.Map;
import java.util.zip.GZIPOutputStream;
import net.minecraft.block.Blocks;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.Camera;
import net.minecraft.client.render.CullingCameraView;
import net.minecraft.client.render.DiffuseLighting;
import net.minecraft.client.render.Frustum;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.client.render.RenderLayer;
import net.minecraft.client.render.WorldRenderer;
import net.minecraft.client.texture.SpriteAtlasTexture;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.effect.StatusEffect;
import net.minecraft.entity.effect.StatusEffectInstance;
import net.minecraft.util.crash.CrashReport;
import net.minecraft.util.math.BlockPos;
import net.minecraft.world.World;
import net.minecraft.world.dimension.Dimension;
import org.lwjgl.opengl.GL11;

/**
 * Draws the blocks of the mesh recording through the client's own four terrain passes, without sky, entities or
 * clouds, and records the pixels with the matrices, fog and light texture behind them. Runs inside one tick, so the
 * world is exactly the recorded one. See docs/block-mesh-oracle.md.
 */
final class PixelProbe implements Closeable {
	private static final int VIEW_CHUNKS = 4;
	private static final int QUIET_PASSES = 20;
	private static final long LIMIT_NANOS = 60_000_000_000L;
	private static final float EYE = 1.62F;
	private static final long NOON = 6000L;

	private final MinecraftClient mc;
	private final GameRenderer renderer;
	private final WorldRenderer world;
	private final DataOutputStream out;
	private final ViewWriter writer;
	private int frame = 1 << 20;

	private PixelProbe(MinecraftClient mc, File file) throws IOException {
		this.mc = mc;
		renderer = mc.gameRenderer;
		world = mc.worldRenderer;
		out = new DataOutputStream(new BufferedOutputStream(new GZIPOutputStream(new FileOutputStream(file), 1 << 16), 1 << 16));
		out.writeBytes("MKPIXL01");
		writer = new ViewWriter(mc, out);
	}

	@Override
	public void close() throws IOException {
		out.close();
	}

	static void record(MinecraftClient mc, List<MeshScenes.Target> scenes, File file) throws IOException {
		int viewDistance = mc.options.viewDistance;
		mc.options.viewDistance = VIEW_CHUNKS;
		mc.options.fancyGraphics = true;
		mc.options.ao = 2;
		mc.options.alternativeBlocks = true;
		mc.options.bobView = false;
		mc.chunkCullingEnabled = false;
		try (PixelProbe probe = new PixelProbe(mc, file)) {
			ChunkBuilds.widenBuffers(probe.world);
			probe.lightmaps();
			probe.views(scenes);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
		mc.options.viewDistance = viewDistance;
	}

	private void lightmaps() throws IOException, ReflectiveOperationException {
		float[] gammas = {0.0F, 0.5F, 1.0F};
		long[] times = {NOON, 12500L, 18000L};
		for (int dimension : new int[] {0, -1, 1}) {
			swapDimension(Dimension.getById(dimension));
			for (long time : times) {
				for (float gamma : gammas) {
					for (float flicker : new float[] {0.0F, 0.4F, -0.4F}) {
						lightmap(dimension, time, gamma, flicker, 0);
					}
					lightmap(dimension, time, gamma, 0.0F, 6000);
					lightmap(dimension, time, gamma, 0.0F, 57);
				}
			}
		}
		swapDimension(Dimension.getById(0));
		mc.options.gamma = 0.0F;
		out.writeByte(0);
	}

	private void swapDimension(Dimension dimension) throws ReflectiveOperationException {
		dimension.copyFromWorld(mc.world);
		field(World.class, "dimension").set(mc.world, dimension);
	}

	private void lightmap(int dimension, long time, float gamma, float flicker, int nightVision) throws IOException, ReflectiveOperationException {
		mc.options.gamma = gamma;
		clearEffects();
		float strength = 0.0F;
		if (nightVision > 0) {
			mc.player.addStatusEffect(new StatusEffectInstance(StatusEffect.NIGHTVISION.id, nightVision));
			strength = (Float) method(GameRenderer.class, "getNightVisionStrength", LivingEntity.class, float.class).invoke(renderer, mc.player, 1.0F);
		}
		writer.updateLightmap(time, flicker);
		out.writeByte(1);
		out.writeInt(dimension);
		writer.light(flicker);
		out.writeFloat(strength);
		clearEffects();
	}

	/** LivingEntity.clearStatusEffects does nothing in a client world. */
	private void clearEffects() throws ReflectiveOperationException {
		((Map<?, ?>) field(LivingEntity.class, "statusEffects").get(mc.player)).clear();
	}

	private void views(List<MeshScenes.Target> scenes) throws IOException, ReflectiveOperationException {
		view("terrain-above", 0.3, 105.2, 0.7, 40.0F, 32.0F, NOON);
		view("terrain-dusk", 0.3, 105.2, 0.7, 130.0F, 32.0F, 12500L);
		view("terrain-night", 0.3, 105.2, 0.7, 220.0F, 32.0F, 18000L);
		BlockPos ground = mc.world.getTopPosition(new BlockPos(4, 0, 4));
		for (int turn = 0; turn < 4; turn++) {
			view("terrain-ground", 4.4, ground.getY() + EYE, 4.6, turn * 90.0F + 20.0F, 12.0F, NOON);
		}
		BlockPos water = water();
		if (water != null) {
			view("underwater", water.getX() + 0.5, water.getY() + 0.5, water.getZ() + 0.5, 65.0F, 10.0F, NOON);
		}
		for (int i = 0; i < scenes.size(); i++) {
			MeshScenes.Target scene = scenes.get(i);
			float yaw = i * 90.0F + 25.0F;
			double back = 13.0;
			double x = scene.x * 16 + 8.3 + Math.sin(Math.toRadians(yaw)) * back;
			double z = scene.z * 16 + 8.6 - Math.cos(Math.toRadians(yaw)) * back;
			view(scene.scene, x, scene.y * 16 + 27.4, z, yaw, 48.0F, i % 3 == 2 ? 18000L : NOON);
		}
		out.writeByte(0);
	}

	private BlockPos water() {
		for (int x = -32; x < 32; x++) {
			for (int z = -32; z < 32; z++) {
				BlockPos pos = new BlockPos(x, 60, z);
				if (mc.world.getBlockState(pos).getBlock() == Blocks.WATER && mc.world.getBlockState(pos.up()).getBlock() == Blocks.WATER) {
					return pos;
				}
			}
		}
		return null;
	}

	private void view(String name, double x, double y, double z, float yaw, float pitch, long time) throws IOException, ReflectiveOperationException {
		mc.player.refreshPositionAndAngles(x, y - EYE, z, yaw, pitch);
		mc.player.prevTickX = mc.player.x;
		mc.player.prevTickY = mc.player.y;
		mc.player.prevTickZ = mc.player.z;
		writer.updateLightmap(time, 0.0F);
		world.reload();
		mc.getFramebuffer().bind(true);
		long until = System.nanoTime() + LIMIT_NANOS;
		int quiet = 0;
		while (quiet < QUIET_PASSES) {
			if (System.nanoTime() > until) {
				throw new IllegalStateException("chunks of view " + name + " were never finished: " + ChunkBuilds.state(world));
			}
			CrashReport crash = (CrashReport) field(MinecraftClient.class, "crashReport").get(mc);
			if (crash != null) {
				throw new IllegalStateException("a chunk of view " + name + " failed", crash.getCause());
			}
			draw();
			quiet = ChunkBuilds.idle(world) ? quiet + 1 : 0;
		}
		out.writeByte(1);
		out.writeUTF(name);
		writer.view();
	}

	/** The terrain part of GameRenderer.renderWorld, in its order and with its state changes. */
	private void draw() throws ReflectiveOperationException {
		Method fog = method(GameRenderer.class, "renderFog", int.class, float.class);
		GlStateManager.enableDepthTest();
		GlStateManager.enableCull();
		GlStateManager.viewport(0, 0, mc.width, mc.height);
		method(GameRenderer.class, "updateFog", float.class).invoke(renderer, 1.0F);
		GlStateManager.clear(GL11.GL_COLOR_BUFFER_BIT | GL11.GL_DEPTH_BUFFER_BIT);
		method(GameRenderer.class, "setupCamera", float.class, int.class).invoke(renderer, 1.0F, 2);
		Camera.update(mc.player, false);
		Frustum.getInstance();
		CullingCameraView view = new CullingCameraView();
		view.setPos(mc.player.x, mc.player.y, mc.player.z);
		GlStateManager.shadeModel(GL11.GL_SMOOTH);
		fog.invoke(renderer, 0, 1.0F);
		mc.getTextureManager().bindTexture(SpriteAtlasTexture.BLOCK_ATLAS_TEX);
		DiffuseLighting.disable();
		world.setupTerrain(mc.player, 1.0, view, frame++, true);
		world.updateChunks(System.nanoTime() + 1_000_000_000L);
		GlStateManager.disableBlend();
		GlStateManager.disableAlphaTest();
		world.renderLayer(RenderLayer.SOLID, 1.0, 2, mc.player);
		GlStateManager.enableAlphaTest();
		GlStateManager.alphaFunc(GL11.GL_GREATER, 0.5F);
		world.renderLayer(RenderLayer.CUTOUT_MIPPED, 1.0, 2, mc.player);
		mc.getTextureManager().getTexture(SpriteAtlasTexture.BLOCK_ATLAS_TEX).pushFilter(false, false);
		world.renderLayer(RenderLayer.CUTOUT, 1.0, 2, mc.player);
		mc.getTextureManager().getTexture(SpriteAtlasTexture.BLOCK_ATLAS_TEX).pop();
		GlStateManager.blendFuncSeparate(770, 771, 1, 0);
		GlStateManager.alphaFunc(GL11.GL_GREATER, 0.1F);
		fog.invoke(renderer, 0, 1.0F);
		GlStateManager.enableBlend();
		GlStateManager.depthMask(false);
		world.renderLayer(RenderLayer.TRANSLUCENT, 1.0, 2, mc.player);
		GlStateManager.depthMask(true);
		GlStateManager.disableBlend();
	}
}
