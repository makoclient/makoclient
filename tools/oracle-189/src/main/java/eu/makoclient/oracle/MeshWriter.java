package eu.makoclient.oracle;

import java.io.BufferedOutputStream;
import java.io.ByteArrayOutputStream;
import java.io.Closeable;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.lang.reflect.Field;
import java.nio.ByteBuffer;
import java.util.List;
import java.util.Map;
import java.util.zip.GZIPOutputStream;
import net.minecraft.block.Block;
import net.minecraft.block.BlockState;
import net.minecraft.block.LeavesBlock;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.FlowerPotBlockEntity;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.BufferBuilder;
import net.minecraft.client.render.VertexFormats;
import net.minecraft.client.texture.Sprite;
import net.minecraft.client.texture.SpriteAtlasTexture;
import net.minecraft.client.world.ChunkRenderCache;
import net.minecraft.item.Item;
import net.minecraft.util.math.BlockPos;
import net.minecraft.world.chunk.Chunk;
import net.minecraft.world.chunk.ChunkSection;
import org.lwjgl.BufferUtils;
import org.lwjgl.opengl.GL11;

/**
 * Writes the block mesh oracle file, read by crates/mako-difftest/tests/mesh_189. Gzip, big endian except the
 * raw vertices (28 bytes each, little endian: position, colour, texture, block and sky light).
 */
final class MeshWriter implements Closeable {
	private static final int LEAVES = 18;
	private static final int LEAVES2 = 161;
	private static final int QUADS = 7;
	private static final int VERTEX_BYTES = 28;

	private final MinecraftClient mc;
	private final DataOutputStream out;
	private final BufferBuilder builder = new BufferBuilder(1 << 16);

	MeshWriter(MinecraftClient mc, File file) throws IOException {
		this.mc = mc;
		out = new DataOutputStream(new BufferedOutputStream(new GZIPOutputStream(new FileOutputStream(file), 1 << 16), 1 << 16));
		out.writeBytes("MKMESH01");
	}

	@Override
	public void close() throws IOException {
		out.close();
	}

	void atlas() throws IOException {
		SpriteAtlasTexture atlas = mc.getSpriteAtlasTexture();
		Map<?, ?> sprites;
		try {
			Field field = SpriteAtlasTexture.class.getDeclaredField("sprites");
			field.setAccessible(true);
			sprites = (Map<?, ?>) field.get(atlas);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
		out.writeInt(sprites.size());
		for (Object value : sprites.values()) {
			Sprite sprite = (Sprite) value;
			out.writeUTF(sprite.getName());
			out.writeInt(sprite.getX());
			out.writeInt(sprite.getY());
			out.writeInt(sprite.getWidth());
			out.writeInt(sprite.getHeight());
			out.writeBoolean(sprite.hasMeta());
		}
		mc.getTextureManager().bindTexture(SpriteAtlasTexture.BLOCK_ATLAS_TEX);
		int levels = mc.options.mipmapLevels + 1;
		out.writeInt(levels);
		GL11.glPixelStorei(GL11.GL_PACK_ALIGNMENT, 1);
		for (int level = 0; level < levels; level++) {
			int width = GL11.glGetTexLevelParameteri(GL11.GL_TEXTURE_2D, level, GL11.GL_TEXTURE_WIDTH);
			int height = GL11.glGetTexLevelParameteri(GL11.GL_TEXTURE_2D, level, GL11.GL_TEXTURE_HEIGHT);
			ByteBuffer pixels = BufferUtils.createByteBuffer(width * height * 4);
			GL11.glGetTexImage(GL11.GL_TEXTURE_2D, level, GL11.GL_RGBA, GL11.GL_UNSIGNED_BYTE, pixels);
			byte[] bytes = new byte[width * height * 4];
			pixels.get(bytes);
			out.writeInt(width);
			out.writeInt(height);
			out.write(bytes);
		}
	}

	void columns(int radius) throws IOException {
		int side = radius * 2 + 1;
		out.writeInt(side * side);
		for (int cx = -radius; cx <= radius; cx++) {
			for (int cz = -radius; cz <= radius; cz++) {
				column(mc.world.getChunk(cx, cz));
			}
		}
	}

	private void column(Chunk chunk) throws IOException {
		out.writeInt(chunk.chunkX);
		out.writeInt(chunk.chunkZ);
		out.write(chunk.getBiomeArray());
		ChunkSection[] sections = chunk.getBlockStorage();
		int mask = 0;
		for (int y = 0; y < sections.length; y++) {
			mask |= sections[y] == null ? 0 : 1 << y;
		}
		out.writeShort(mask);
		for (ChunkSection section : sections) {
			if (section == null) {
				continue;
			}
			for (char state : section.getBlockStates()) {
				out.writeChar(state);
			}
			out.write(section.getBlockLight().getValue());
			out.write(section.getSkyLight().getValue());
		}
		int pots = 0;
		for (BlockEntity entity : chunk.getBlockEntities().values()) {
			pots += entity instanceof FlowerPotBlockEntity ? 1 : 0;
		}
		out.writeInt(pots);
		for (BlockEntity entity : chunk.getBlockEntities().values()) {
			if (entity instanceof FlowerPotBlockEntity) {
				FlowerPotBlockEntity pot = (FlowerPotBlockEntity) entity;
				out.writeInt(pot.getPos().getX());
				out.writeInt(pot.getPos().getY());
				out.writeInt(pot.getPos().getZ());
				out.writeShort(pot.getItem() == null ? 0 : Item.getRawId(pot.getItem()));
				out.writeInt(pot.getData());
			}
		}
	}

	/** Meshes the sections with one combination of video settings, the way the chunk render thread does. */
	void meshes(List<MeshScenes.Target> targets, boolean fancy, int ao, boolean alternatives) throws IOException {
		mc.options.fancyGraphics = fancy;
		mc.options.ao = ao;
		mc.options.alternativeBlocks = alternatives;
		((LeavesBlock) Block.getById(LEAVES)).setGraphics(fancy);
		((LeavesBlock) Block.getById(LEAVES2)).setGraphics(fancy);
		for (MeshScenes.Target target : targets) {
			out.writeByte(1);
			out.writeUTF(target.scene);
			out.writeBoolean(fancy);
			out.writeByte(ao);
			out.writeBoolean(alternatives);
			out.writeInt(target.x);
			out.writeInt(target.y);
			out.writeInt(target.z);
			section(target);
		}
	}

	void end() throws IOException {
		out.writeByte(0);
	}

	private void section(MeshScenes.Target target) throws IOException {
		BlockPos origin = new BlockPos(target.x * 16, target.y * 16, target.z * 16);
		ChunkRenderCache view = new ChunkRenderCache(mc.world, origin.add(-1, -1, -1), origin.add(16, 16, 16), 1);
		ByteArrayOutputStream blocks = new ByteArrayOutputStream();
		DataOutputStream data = new DataOutputStream(blocks);
		int count = 0;
		// The view keeps the light its first reader asked for, so the order must be the client's own.
		for (BlockPos pos : BlockPos.iterate(origin, origin.add(15, 15, 15))) {
			int cell = (pos.getY() & 15) << 8 | (pos.getZ() & 15) << 4 | pos.getX() & 15;
			BlockState state = view.getBlockState(pos);
			Block block = state.getBlock();
			if (block.getBlockType() == -1) {
				continue;
			}
			builder.begin(QUADS, VertexFormats.BLOCK);
			builder.offset(-origin.getX(), -origin.getY(), -origin.getZ());
			mc.getBlockRenderManager().renderBlock(state, pos, view, builder);
			builder.end();
			int vertices = builder.getVertexCount();
			if (vertices > 0) {
				byte[] bytes = new byte[vertices * VERTEX_BYTES];
				ByteBuffer raw = builder.getByteBuffer().duplicate();
				raw.position(0);
				raw.get(bytes);
				data.writeShort(cell);
				data.writeByte(block.getRenderLayerType().ordinal());
				data.writeShort(vertices);
				data.write(bytes);
				count++;
			}
			builder.reset();
		}
		builder.offset(0.0, 0.0, 0.0);
		out.writeInt(count);
		blocks.writeTo(out);
	}
}
