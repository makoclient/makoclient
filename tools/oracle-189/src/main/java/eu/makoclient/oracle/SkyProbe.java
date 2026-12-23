package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;
import static eu.makoclient.oracle.Reflection.method;

import com.mojang.blaze3d.platform.GlStateManager;
import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import java.util.Arrays;
import java.util.Map;
import net.minecraft.block.Block;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.client.render.WorldRenderer;
import net.minecraft.client.render.DiffuseLighting;
import net.minecraft.enchantment.Enchantment;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.effect.StatusEffect;
import net.minecraft.entity.effect.StatusEffectInstance;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Vec3d;
import net.minecraft.world.World;
import net.minecraft.world.biome.Biome;
import net.minecraft.world.dimension.Dimension;
import org.lwjgl.opengl.GL11;
import org.lwjgl.util.glu.Project;

/** Draws the sky and the clouds without the world. See docs/block-mesh-oracle.md. */
final class SkyProbe {
	private static final int SIZE = 480;
	private static final double X = 8.3;
	private static final double Z = 9.6;
	private static final int HELMET = 3;
	private static final byte HELL = 8;
	private static final byte END = 9;

	private final MinecraftClient mc;
	private final GameRenderer renderer;
	private final DataOutputStream out;
	private final ViewWriter writer;

	private SkyProbe(MinecraftClient mc, DataOutputStream out) {
		this.mc = mc;
		this.out = out;
		renderer = mc.gameRenderer;
		writer = new ViewWriter(mc, out);
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		int distance = mc.options.viewDistance;
		Dimension overworld = mc.world.dimension;
		Easel.record(mc, file, "MKSKYS01", (out, easel) -> {
			mc.width = SIZE;
			mc.height = SIZE;
			SkyProbe probe = new SkyProbe(mc, out);
			for (SkyCases.Case sky : SkyCases.all()) {
				probe.draw(sky, overworld);
			}
			probe.enter(overworld, (byte) 1);
			probe.set("prevFogColor", 1.0F);
			probe.set("fogColor", 1.0F);
			probe.set("skyDarkness", 0.0F);
			probe.set("lastSkyDarkness", 0.0F);
			mc.world.setRainGradient(0.0F);
			mc.world.setThunderGradient(0.0F);
			field(World.class, "field_4553").setInt(mc.world, 0);
			mc.world.setTimeOfDay(6000L);
			mc.player.inventory.armor[HELMET] = null;
			((Map<?, ?>) field(LivingEntity.class, "statusEffects").get(mc.player)).clear();
		});
		mc.options.viewDistance = distance;
	}

	private void set(String name, float value) throws ReflectiveOperationException {
		field(GameRenderer.class, name).setFloat(renderer, value);
	}

	private void enter(Dimension dimension, byte biome) throws ReflectiveOperationException {
		field(World.class, "dimension").set(mc.world, dimension);
		Arrays.fill(mc.world.getChunk(new BlockPos(X, 0.0, Z)).getBiomeArray(), biome);
	}

	private void effect(StatusEffect effect, int duration) {
		if (duration > 0) {
			mc.player.addStatusEffect(new StatusEffectInstance(effect.id, duration, 0));
		}
	}

	private void apply(SkyCases.Case sky, Dimension overworld) throws ReflectiveOperationException {
		Dimension dimension = overworld;
		if (sky.dimension != 0) {
			dimension = Dimension.getById(sky.dimension);
			dimension.copyFromWorld(mc.world);
		}
		enter(dimension, sky.dimension == 0 ? (byte) 1 : sky.dimension == 1 ? END : HELL);
		mc.options.viewDistance = sky.chunks;
		mc.options.cloudMode = sky.clouds;
		mc.world.setTimeOfDay(sky.time);
		mc.world.setRainGradient(sky.rain);
		mc.world.setThunderGradient(sky.thunder);
		field(World.class, "field_4553").setInt(mc.world, sky.flash);
		set("prevFogColor", sky.light);
		set("fogColor", sky.light);
		set("skyDarkness", sky.darkness);
		set("lastSkyDarkness", sky.darkness);
		field(WorldRenderer.class, "ticks").setInt(mc.worldRenderer, sky.ticks);
		((Map<?, ?>) field(LivingEntity.class, "statusEffects").get(mc.player)).clear();
		effect(StatusEffect.BLINDNESS, sky.blind);
		effect(StatusEffect.NIGHTVISION, sky.nightVision);
		effect(StatusEffect.WATER_BREATHING, sky.breathing ? 100 : 0);
		ItemStack helmet = null;
		if (sky.respiration > 0) {
			helmet = new ItemStack(Item.byRawId(310));
			helmet.addEnchantment(Enchantment.byRawId(5), sky.respiration);
		}
		mc.player.inventory.armor[HELMET] = helmet;
		mc.player.refreshPositionAndAngles(X, sky.y, Z, sky.yaw, sky.pitch);
		mc.player.headYaw = sky.yaw;
		mc.player.prevHeadYaw = sky.yaw;
		mc.player.prevTickX = mc.player.x;
		mc.player.prevTickY = mc.player.y;
		mc.player.prevTickZ = mc.player.z;
	}

	private void draw(SkyCases.Case sky, Dimension overworld) throws IOException, ReflectiveOperationException {
		apply(sky, overworld);
		BlockPos eyes = new BlockPos(X, sky.y + mc.player.getEyeHeight(), Z);
		BlockPos above = eyes.up();
		Block before = mc.world.getBlockState(eyes).getBlock();
		int data = before.getData(mc.world.getBlockState(eyes));
		Block beforeAbove = mc.world.getBlockState(above).getBlock();
		int dataAbove = beforeAbove.getData(mc.world.getBlockState(above));
		mc.world.setBlockState(eyes, Block.getById(sky.medium).getDefaultState(), 0);
		mc.world.setBlockState(above, Block.getById(sky.medium).getDefaultState(), 0);
		clear();
		describe(sky);
		sky();
		writer.view();
		clouds();
		writer.view();
		mc.world.setBlockState(eyes, before.stateFromData(data), 0);
		mc.world.setBlockState(above, beforeAbove.stateFromData(dataAbove), 0);
	}

	private void clear() throws ReflectiveOperationException {
		GlStateManager.enableDepthTest();
		GlStateManager.depthMask(true);
		GlStateManager.enableCull();
		GlStateManager.enableTexture();
		GlStateManager.disableBlend();
		GlStateManager.viewport(0, 0, SIZE, SIZE);
		DiffuseLighting.disable();
		renderer.disableLightmap();
		method(GameRenderer.class, "updateFog", float.class).invoke(renderer, 1.0F);
		GlStateManager.clear(GL11.GL_COLOR_BUFFER_BIT | GL11.GL_DEPTH_BUFFER_BIT);
		method(GameRenderer.class, "setupCamera", float.class, int.class).invoke(renderer, 1.0F, 2);
	}

	/** Writes what decides the look and the colours that the client makes of it. */
	private void describe(SkyCases.Case sky) throws IOException, ReflectiveOperationException {
		BlockPos at = new BlockPos(mc.player);
		Biome biome = mc.world.getBiome(at);
		out.writeByte(1);
		out.writeUTF(sky.name);
		out.writeInt(sky.dimension);
		out.writeDouble(sky.time + 1.0);
		out.writeInt(sky.chunks);
		out.writeFloat(mc.world.getRainGradient(1.0F));
		out.writeFloat(mc.world.getThunderGradient(1.0F));
		out.writeFloat(Math.max(0.0F, Math.min(1.0F, sky.flash - 1.0F)));
		out.writeFloat(biome.getTemperature(at));
		out.writeFloat(mc.player.getEyeHeight());
		out.writeFloat(sky.light);
		out.writeFloat(sky.darkness);
		out.writeInt(sky.medium);
		out.writeInt(sky.respiration);
		out.writeBoolean(sky.breathing);
		out.writeInt(sky.blind);
		out.writeFloat(sky.nightVision > 0 ? (float) method(GameRenderer.class, "getNightVisionStrength", LivingEntity.class, float.class).invoke(renderer, mc.player, 1.0F) : 0.0F);
		out.writeInt(sky.clouds);
		out.writeInt(sky.ticks);
		for (String name : new String[] {"fogRed", "fogGreen", "fogBlue"}) {
			out.writeFloat(field(GameRenderer.class, name).getFloat(renderer));
		}
		for (Vec3d color : new Vec3d[] {mc.world.method_3631(mc.player, 1.0F), mc.world.getCloudColor(1.0F)}) {
			out.writeFloat((float) color.x);
			out.writeFloat((float) color.y);
			out.writeFloat((float) color.z);
		}
	}

	private void reach(float far) throws ReflectiveOperationException {
		GlStateManager.matrixMode(GL11.GL_PROJECTION);
		GlStateManager.loadIdentity();
		float fov = (float) method(GameRenderer.class, "getFov", float.class, boolean.class).invoke(renderer, 1.0F, true);
		Project.gluPerspective(fov, 1.0F, 0.05F, far);
		GlStateManager.matrixMode(GL11.GL_MODELVIEW);
	}

	private void sky() throws ReflectiveOperationException {
		float far = mc.options.viewDistance * 16;
		method(GameRenderer.class, "renderFog", int.class, float.class).invoke(renderer, -1, 1.0F);
		reach(far * 2.0F);
		mc.worldRenderer.renderSky(1.0F, 2);
		reach(far * 1.4142135F);
	}

	private void clouds() throws ReflectiveOperationException {
		method(GameRenderer.class, "renderFog", int.class, float.class).invoke(renderer, 0, 1.0F);
		GlStateManager.shadeModel(GL11.GL_SMOOTH);
		method(GameRenderer.class, "renderClouds", WorldRenderer.class, float.class, int.class).invoke(renderer, mc.worldRenderer, 1.0F, 2);
	}
}
