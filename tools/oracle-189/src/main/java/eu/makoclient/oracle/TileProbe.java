package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;

import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.block.Block;
import net.minecraft.block.Blocks;
import net.minecraft.block.entity.BeaconBlockEntity;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.ChestBlockEntity;
import net.minecraft.block.entity.EnchantingTableBlockEntity;
import net.minecraft.block.entity.EnderChestBlockEntity;
import net.minecraft.block.entity.MobSpawnerBlockEntity;
import net.minecraft.block.entity.SignBlockEntity;
import net.minecraft.block.entity.SpawnerBlockEntityBehavior;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.Camera;
import net.minecraft.client.render.block.entity.BlockEntityRenderDispatcher;
import net.minecraft.nbt.NbtCompound;
import net.minecraft.nbt.NbtException;
import net.minecraft.nbt.NbtIo;
import net.minecraft.nbt.StringNbtReader;
import net.minecraft.text.LiteralText;
import net.minecraft.util.math.BlockPos;

/**
 * Draws every block of {@link TileCases} on its own through the client's block entity renderers and records the
 * pixels. See docs/block-mesh-oracle.md.
 */
final class TileProbe {
	private static final BlockPos AT = new BlockPos(8, 200, 8);
	private static final double DISTANCE = 2.4;
	private static final float[][] ANGLES = {{30.0F, 25.0F}, {195.0F, -20.0F}};

	private final MinecraftClient mc;
	private final DataOutputStream out;
	private final Easel easel;

	private TileProbe(MinecraftClient mc, DataOutputStream out, Easel easel) {
		this.mc = mc;
		this.out = out;
		this.easel = easel;
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		Easel.record(mc, file, "MKTILE02", (out, easel) -> {
			TileProbe probe = new TileProbe(mc, out, easel);
			for (TileCases.Case tile : TileCases.all()) {
				probe.draw(tile);
			}
		});
	}

	private void draw(TileCases.Case tile) throws IOException, ReflectiveOperationException, NbtException {
		List<BlockPos> places = new ArrayList<>();
		places.add(AT);
		if (tile.isDouble()) {
			places.add(AT.add(tile.dx, 0, tile.dz));
		}
		out.writeByte(1);
		out.writeUTF(tile.name);
		out.writeInt(tile.state);
		for (int[] block : tile.around) {
			mc.world.setBlockState(AT.add(block[0], block[1], block[2]), Block.BLOCK_STATES.fromId(block[3] << 4 | block[4]), 2);
		}
		out.writeInt(places.size());
		List<BlockEntity> entities = new ArrayList<>();
		for (BlockPos pos : places) {
			mc.world.setBlockState(pos, Block.BLOCK_STATES.fromId(tile.state), 2);
			entities.add(mc.world.getBlockEntity(pos));
			out.writeInt(pos.getX());
			out.writeInt(pos.getY());
			out.writeInt(pos.getZ());
			out.writeInt(mc.world.getLight(pos, 0));
		}
		for (BlockEntity entity : entities) {
			fill(entity, tile);
			pose(entity, tile.pose);
		}
		data(entities.get(0), tile);
		for (float[] angle : ANGLES) {
			view(entities, tile, angle[0], angle[1]);
		}
		for (BlockPos pos : places) {
			mc.world.setBlockState(pos, Blocks.AIR.getDefaultState(), 2);
		}
		for (int[] block : tile.around) {
			mc.world.setBlockState(AT.add(block[0], block[1], block[2]), Blocks.AIR.getDefaultState(), 2);
		}
	}

	private void pose(BlockEntity entity, float[] pose) throws ReflectiveOperationException {
		if (entity instanceof BeaconBlockEntity) {
			((BeaconBlockEntity) entity).tickBeacon();
			field(BeaconBlockEntity.class, "beamSpeed").setFloat(entity, 1.0F);
			field(BeaconBlockEntity.class, "lastBeamRenderTime").setLong(entity, mc.world.getLastUpdateTime());
		} else if (entity instanceof MobSpawnerBlockEntity) {
			for (String angle : new String[] {"mobAngle", "mobAngleNext"}) {
				field(SpawnerBlockEntityBehavior.class, angle).setDouble(((MobSpawnerBlockEntity) entity).getLogic(), pose[0] / 10.0F);
			}
		} else if (entity instanceof EnchantingTableBlockEntity) {
			EnchantingTableBlockEntity table = (EnchantingTableBlockEntity) entity;
			table.ticks = (int) pose[0];
			table.openBookAngle = table.openBookAnglePrev = pose[1];
			table.nextPageAngle = table.pageAngle = pose[2];
			table.nextPageTurningSpeed = table.pageTurningSpeed = pose[3];
		}
	}

	private static void fill(BlockEntity entity, TileCases.Case tile) throws NbtException {
		if (!tile.nbt.isEmpty()) {
			NbtCompound nbt = new NbtCompound();
			entity.toNbt(nbt);
			nbt.copyFrom(StringNbtReader.parse(tile.nbt));
			entity.fromNbt(nbt);
		}
		if (entity instanceof SignBlockEntity) {
			for (int i = 0; i < tile.lines.length; i++) {
				((SignBlockEntity) entity).text[i] = new LiteralText(tile.lines[i]);
			}
		}
		float lid = 0.0F;
		for (int i = 0; i < tile.lidTicks; i++) {
			lid = Math.min(lid + 0.1F, 1.0F);
		}
		if (entity instanceof ChestBlockEntity) {
			((ChestBlockEntity) entity).animationAngle = lid;
			((ChestBlockEntity) entity).animationAnglePrev = lid;
		} else if (entity instanceof EnderChestBlockEntity) {
			((EnderChestBlockEntity) entity).animationProgress = lid;
			((EnderChestBlockEntity) entity).lastAnimationProgress = lid;
		}
	}

	private void data(BlockEntity entity, TileCases.Case tile) throws IOException {
		for (String line : tile.lines) {
			out.writeUTF(line);
		}
		out.writeInt(tile.lidTicks);
		out.writeInt(tile.around.length);
		for (int[] block : tile.around) {
			out.writeInt(AT.getX() + block[0]);
			out.writeInt(AT.getY() + block[1]);
			out.writeInt(AT.getZ() + block[2]);
			out.writeInt(block[3] << 4 | block[4]);
		}
		out.writeInt(tile.pose.length);
		for (float value : tile.pose) {
			out.writeFloat(value);
		}
		out.writeLong(mc.world.getLastUpdateTime());
		NbtCompound nbt = new NbtCompound();
		entity.toNbt(nbt);
		NbtIo.write(nbt, out);
	}

	private void view(List<BlockEntity> entities, TileCases.Case tile, float yaw, float pitch) throws IOException, ReflectiveOperationException {
		double[] centre = {AT.getX() + 0.5 + tile.dx * 0.5, AT.getY() + 0.6, AT.getZ() + 0.5 + tile.dz * 0.5};
		easel.begin(centre, DISTANCE, yaw, pitch);
		Camera.update(mc.player, false);
		BlockEntityRenderDispatcher dispatcher = BlockEntityRenderDispatcher.INSTANCE;
		dispatcher.updateCamera(mc.world, mc.getTextureManager(), mc.textRenderer, mc.player, 1.0F);
		BlockEntityRenderDispatcher.CAMERA_X = mc.player.x;
		BlockEntityRenderDispatcher.CAMERA_Y = mc.player.y;
		BlockEntityRenderDispatcher.CAMERA_Z = mc.player.z;
		for (BlockEntity entity : entities) {
			dispatcher.renderEntity(entity, 0.0F, -1);
		}
		easel.finish();
	}
}
