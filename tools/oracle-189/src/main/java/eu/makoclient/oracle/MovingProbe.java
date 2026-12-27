package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;

import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import net.minecraft.block.Block;
import net.minecraft.block.BlockState;
import net.minecraft.block.Blocks;
import net.minecraft.block.entity.PistonBlockEntity;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.block.entity.BlockEntityRenderDispatcher;
import net.minecraft.client.render.entity.EntityRenderDispatcher;
import net.minecraft.entity.FallingBlockEntity;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Direction;

/**
 * Draws pushed and falling blocks between others that shade them, and records the pixels with the blocks and light
 * around. See docs/block-mesh-oracle.md.
 */
final class MovingProbe {
	private static final BlockPos AT = new BlockPos(8, 200, 8);
	private static final int REACH = 2;
	private static final double DISTANCE = 3.0;
	private static final float[][] ANGLES = {{30.0F, 25.0F}, {195.0F, -20.0F}};
	private static final int FALLING = 0;
	private static final int PUSHED = 1;
	/** A piston that pulls its head back, drawn with it. Nothing is around, as the client hides covered sides of it. */
	private static final int RETRACTING = 2;
	private static final int PISTON = 33;
	private static final int STICKY_PISTON = 29;
	private static final int HEAD = 34;
	private static final int EAST = 5;
	/** Id and metadata. */
	private static final int[][] PUSHABLE = {{1, 0}, {2, 0}, {5, 2}, {12, 1}, {17, 4}, {18, 0}, {20, 0}, {35, 14}, {44, 0}, {44, 8}, {53, 1}, {79, 0}, {85, 0}, {89, 0}, {95, 14}, {152, 0}, {165, 0}, {170, 4}, {33, 1}};
	private static final int[][] FALLS = {{12, 0}, {12, 1}, {13, 0}, {122, 0}, {145, 0}, {145, 5}, {2, 0}};
	private static final float[] PROGRESS = {0.25F, 0.75F};
	/** Blocks around that throw shade and light: place, id. */
	private static final int[][] AROUND = {{-1, 0, 1, 1}, {-1, 1, 1, 1}, {0, 0, -1, 1}, {2, 0, -2, 89}};

	private final MinecraftClient mc;
	private final DataOutputStream out;
	private final Easel easel;

	private MovingProbe(MinecraftClient mc, DataOutputStream out, Easel easel) {
		this.mc = mc;
		this.out = out;
		this.easel = easel;
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		boolean shadows = mc.options.entityShadows;
		mc.options.entityShadows = false;
		try {
			Easel.record(mc, file, "MKMOVE01", (out, easel) -> new MovingProbe(mc, out, easel).all());
		} finally {
			mc.options.entityShadows = shadows;
		}
	}

	private void all() throws IOException, ReflectiveOperationException {
		for (float progress : PROGRESS) {
			for (int facing = 0; facing < 6; facing++) {
				for (int sticky : new int[] {0, 8}) {
					piston("head" + facing + "-" + sticky + "-" + progress, PUSHED, HEAD << 4 | facing | sticky, facing, progress);
					int base = sticky == 0 ? PISTON : STICKY_PISTON;
					piston("retract" + facing + "-" + sticky + "-" + progress, RETRACTING, base << 4 | facing, facing, progress);
				}
			}
			for (int[] block : PUSHABLE) {
				piston("pushed" + block[0] + "-" + block[1] + "-" + progress, PUSHED, block[0] << 4 | block[1], EAST, progress);
			}
		}
		surround(true);
		for (float height : new float[] {0.1F, 0.6F}) {
			for (int[] block : FALLS) {
				falling("falling" + block[0] + "-" + block[1] + "-" + height, block[0] << 4 | block[1], height);
			}
		}
		surround(false);
	}

	private void surround(boolean on) {
		for (int x = -REACH; x <= REACH; x++) {
			for (int z = -REACH; z <= REACH; z++) {
				set(AT.add(x, -1, z), on ? Blocks.STONE.getDefaultState() : Blocks.AIR.getDefaultState());
			}
		}
		for (int[] block : AROUND) {
			set(AT.add(block[0], block[1], block[2]), Block.BLOCK_STATES.fromId(on ? block[3] << 4 : 0));
		}
	}

	private void set(BlockPos pos, BlockState state) {
		mc.world.setBlockState(pos, state, 2);
	}

	private void piston(String name, int mode, int state, int facing, float progress) throws IOException, ReflectiveOperationException {
		surround(mode == PUSHED);
		set(AT, Block.BLOCK_STATES.fromId(36 << 4 | facing));
		PistonBlockEntity entity = new PistonBlockEntity(Block.BLOCK_STATES.fromId(state), Direction.getById(facing), mode == PUSHED, mode == RETRACTING);
		mc.world.setBlockEntity(AT, entity);
		field(PistonBlockEntity.class, "progress").setFloat(entity, progress);
		field(PistonBlockEntity.class, "lastProgress").setFloat(entity, progress);
		head(name, mode, state, facing, progress);
		for (float[] angle : ANGLES) {
			begin(angle);
			BlockEntityRenderDispatcher dispatcher = BlockEntityRenderDispatcher.INSTANCE;
			dispatcher.updateCamera(mc.world, mc.getTextureManager(), mc.textRenderer, mc.player, 1.0F);
			BlockEntityRenderDispatcher.CAMERA_X = mc.player.x;
			BlockEntityRenderDispatcher.CAMERA_Y = mc.player.y;
			BlockEntityRenderDispatcher.CAMERA_Z = mc.player.z;
			dispatcher.renderEntity(entity, 0.0F, -1);
			easel.finish();
		}
		mc.world.removeBlockEntity(AT);
		set(AT, Blocks.AIR.getDefaultState());
	}

	private void falling(String name, int state, float height) throws IOException, ReflectiveOperationException {
		double x = AT.getX() + 0.5;
		double y = AT.getY() + height;
		double z = AT.getZ() + 0.5;
		FallingBlockEntity entity = new FallingBlockEntity(mc.world, x, y, z, Block.BLOCK_STATES.fromId(state));
		entity.refreshPositionAndAngles(x, y, z, 0.0F, 0.0F);
		entity.prevTickX = x;
		entity.prevTickY = y;
		entity.prevTickZ = z;
		head(name, FALLING, state, 0, height);
		for (float[] angle : ANGLES) {
			begin(angle);
			EntityRenderDispatcher dispatcher = mc.getEntityRenderManager();
			dispatcher.updateCamera(mc.world, mc.textRenderer, mc.player, null, mc.options, 1.0F);
			dispatcher.updateCamera(mc.player.x, mc.player.y, mc.player.z);
			dispatcher.renderEntity(entity, 1.0F);
			easel.finish();
		}
	}

	private void begin(float[] angle) throws ReflectiveOperationException {
		easel.begin(new double[] {AT.getX() + 0.5, AT.getY() + 0.5, AT.getZ() + 0.5}, DISTANCE, angle[0], angle[1]);
	}

	private void head(String name, int mode, int state, int facing, float progress) throws IOException {
		out.writeByte(1);
		out.writeUTF(name);
		out.writeInt(mode);
		out.writeInt(state);
		out.writeInt(facing);
		out.writeFloat(progress);
		out.write(mc.world.getChunk(AT).getBiomeArray());
		out.writeInt(AT.getX());
		out.writeInt(AT.getY());
		out.writeInt(AT.getZ());
		out.writeInt(REACH);
		for (int y = -REACH; y <= REACH; y++) {
			for (int z = -REACH; z <= REACH; z++) {
				for (int x = -REACH; x <= REACH; x++) {
					BlockPos pos = AT.add(x, y, z);
					out.writeInt(Block.BLOCK_STATES.getId(mc.world.getBlockState(pos)));
					out.writeInt(mc.world.getLight(pos, 0));
				}
			}
		}
	}
}
