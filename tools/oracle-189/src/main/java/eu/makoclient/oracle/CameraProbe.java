package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;
import static eu.makoclient.oracle.Reflection.method;

import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import java.util.Map;
import net.minecraft.block.Block;
import net.minecraft.client.MinecraftClient;
import net.minecraft.entity.player.ClientPlayerEntity;
import net.minecraft.client.render.GameRenderer;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.effect.StatusEffect;
import net.minecraft.entity.effect.StatusEffectInstance;
import net.minecraft.entity.player.PlayerEntity;
import net.minecraft.util.math.BlockPos;

/** Writes the matrices of the camera in every view. See docs/block-mesh-oracle.md. */
final class CameraProbe {
	private static final double X = 8.37;
	private static final double Y = 200.0;
	private static final double Z = 8.71;
	private static final int REACH = 5;
	/** Air, stone, slabs, stairs, a fence, glass panes, tall grass, a torch, water, a trapdoor, snow and a carpet. */
	private static final int[][] BLOCKS = {{0, 0}, {1, 0}, {44, 0}, {44, 8}, {53, 1}, {85, 0}, {102, 0}, {31, 1}, {50, 5}, {9, 0}, {96, 4}, {78, 2}, {171, 0}};
	private static final int[] YAWS = {0, 37, 90, 200, 315};
	private static final int[] PITCHES = {-90, -60, -20, 0, 35, 90};
	private static final int BED = 26;
	private static final int WATER = 9;

	private final MinecraftClient mc;
	private final ClientPlayerEntity player;
	private final GameRenderer renderer;
	private final DataOutputStream out;
	private final ViewWriter writer;

	private CameraProbe(MinecraftClient mc, DataOutputStream out) {
		this.mc = mc;
		this.out = out;
		player = mc.player;
		renderer = mc.gameRenderer;
		writer = new ViewWriter(mc, out);
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		boolean bob = mc.options.bobView;
		Easel.record(mc, file, "MKCAMR01", (out, easel) -> {
			mc.options.bobView = false;
			field(GameRenderer.class, "movementFovMultiplier").setFloat(mc.gameRenderer, 1.0F);
			field(GameRenderer.class, "lastMovementFovMultiplier").setFloat(mc.gameRenderer, 1.0F);
			CameraProbe probe = new CameraProbe(mc, out);
			probe.views();
			probe.beds();
			probe.warps();
			probe.fields();
			mc.options.perspective = 0;
			mc.options.bobView = bob;
		});
	}

	private void place(int x, int y, int z, int id, int data) {
		mc.world.setBlockState(new BlockPos(x, y, z), Block.getById(id).stateFromData(data), 0);
	}

	/** Fills the cells around the eyes, but not those next to them, in a pattern with holes. */
	private void fill(int id, int data) {
		int eye = (int) Math.floor(Y + 1.62);
		for (int x = 8 - REACH; x <= 8 + REACH; x++) {
			for (int y = eye - REACH; y <= eye + REACH; y++) {
				for (int z = 8 - REACH; z <= 8 + REACH; z++) {
					int distance = Math.max(Math.abs(x - 8), Math.max(Math.abs(y - eye), Math.abs(z - 8)));
					if (distance > 1 && (x * 7 + y * 3 + z * 5) % 4 != 0) {
						place(x, y, z, id, data);
					}
				}
			}
		}
	}

	private void stand(double y, float yaw, float pitch) {
		player.refreshPositionAndAngles(X, y, Z, yaw, pitch);
		player.prevTickX = player.x;
		player.prevTickY = player.y;
		player.prevTickZ = player.z;
	}

	private void write(int kind, int id, int data) throws IOException, ReflectiveOperationException {
		method(GameRenderer.class, "setupCamera", float.class, int.class).invoke(renderer, 1.0F, 2);
		out.writeByte(1);
		out.writeInt(kind);
		out.writeInt(id);
		out.writeInt(data);
		out.writeInt(mc.options.perspective);
		out.writeFloat(player.yaw);
		out.writeFloat(player.pitch);
		out.writeFloat(player.getEyeHeight());
		writer.camera();
	}

	private void views() throws IOException, ReflectiveOperationException {
		for (int[] block : BLOCKS) {
			fill(block[0], block[1]);
			for (int perspective = 0; perspective < 3; perspective++) {
				mc.options.perspective = perspective;
				for (int yaw : YAWS) {
					for (int pitch : PITCHES) {
						stand(Y, yaw, pitch);
						write(0, block[0], block[1]);
					}
				}
			}
			fill(0, 0);
		}
	}

	private void beds() throws IOException, ReflectiveOperationException {
		field(PlayerEntity.class, "inBed").setBoolean(player, true);
		for (int side = 0; side < 4; side++) {
			place(8, (int) Y, 8, BED, side | 8);
			mc.options.perspective = side % 3;
			stand(Y + 0.6875, 40.0F, 25.0F);
			write(1, BED, side | 8);
		}
		place(8, (int) Y, 8, 0, 0);
		mc.options.perspective = 0;
		stand(Y + 0.6875, 40.0F, 25.0F);
		write(1, 0, 0);
		field(PlayerEntity.class, "inBed").setBoolean(player, false);
	}

	private void warps() throws IOException, ReflectiveOperationException {
		stand(Y, 30.0F, 10.0F);
		int ticks = field(GameRenderer.class, "ticks").getInt(renderer);
		for (int nausea = 0; nausea < 2; nausea++) {
			if (nausea == 1) {
				player.addStatusEffect(new StatusEffectInstance(StatusEffect.NAUSEA.id, 200, 0));
			}
			for (int step = 1; step <= 10; step++) {
				player.timeInPortal = step / 10.0F;
				player.lastTimeInPortal = player.timeInPortal;
				field(GameRenderer.class, "ticks").setInt(renderer, step * 47);
				write(2, step, nausea);
			}
		}
		((Map<?, ?>) field(LivingEntity.class, "statusEffects").get(player)).clear();
		player.timeInPortal = 0.0F;
		player.lastTimeInPortal = 0.0F;
		field(GameRenderer.class, "ticks").setInt(renderer, ticks);
	}

	/** In water, and dying for some ticks. */
	private void fields() throws IOException, ReflectiveOperationException {
		int eye = (int) Math.floor(Y + 1.62);
		write(3, 0, -1);
		place(8, eye, 8, WATER, 0);
		place(8, eye + 1, 8, WATER, 0);
		write(3, WATER, -1);
		place(8, eye, 8, 0, 0);
		place(8, eye + 1, 8, 0, 0);
		float health = player.getHealth();
		player.setHealth(0.0F);
		for (int ticks : new int[] {0, 5, 20, 200}) {
			player.deathTime = ticks;
			write(3, 0, ticks);
		}
		player.deathTime = 0;
		player.setHealth(health);
	}
}
