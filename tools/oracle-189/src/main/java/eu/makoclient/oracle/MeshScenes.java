package eu.makoclient.oracle;

import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import net.minecraft.block.Block;
import net.minecraft.block.BlockState;
import net.minecraft.block.entity.BlockEntity;
import net.minecraft.block.entity.FlowerPotBlockEntity;
import net.minecraft.client.world.ClientWorld;
import net.minecraft.item.Item;
import net.minecraft.util.math.BlockPos;
import net.minecraft.world.biome.Biome;
import net.minecraft.world.chunk.Chunk;

/** Builds the synthetic scenes of the block mesh oracle in the air above the terrain, in the client world only. */
final class MeshScenes {
	static final class Target {
		final String scene;
		final int x;
		final int y;
		final int z;

		Target(String scene, int x, int y, int z) {
			this.scene = scene;
			this.x = x;
			this.y = y;
			this.z = z;
		}
	}

	private static final int CLIENT_ONLY = 2;
	private static final int SIDE = 6;
	private static final int FIRST_COLUMN = -3;
	private static final int[] LAYERS = {10, 13};
	private static final int COPIES = 2;

	private static final Object[][] FAMILIES = {
			{"connections", 0.6F, new int[] {85, 113, 188, 189, 190, 191, 192, 107, 183, 184, 185, 186, 187, 139, 101, 102, 160, 1, 20}},
			{"redstone", 0.6F, new int[] {55, 55, 55, 75, 76, 93, 94, 149, 150, 69, 77, 143, 1, 1, 152, 123, 124, 28, 27, 66, 157, 70, 72, 147, 148}},
			{"stairs", 0.7F, new int[] {53, 67, 108, 109, 114, 128, 134, 135, 136, 156, 163, 164, 180, 44, 126, 182, 43}},
			{"water", 0.8F, new int[] {8, 9, 8, 9, 1, 20, 79, 18, 44}},
			{"lava", 0.8F, new int[] {10, 11, 10, 11, 1, 20}},
			{"fire", 0.6F, new int[] {51, 51, 87, 5, 17, 35, 1}},
			{"plants", 0.6F, new int[] {2, 60, 31, 37, 38, 175, 6, 32, 39, 40, 59, 83, 104, 105, 141, 142, 115, 127, 106, 111, 86, 103}},
			{"doors", 0.6F, new int[] {64, 71, 193, 194, 195, 196, 197, 96, 167, 1}},
			{"pots", 0.5F, new int[] {140, 140, 140, 1}},
			{"tripwire", 0.6F, new int[] {131, 132, 132, 1}},
			{"cubes", 0.9F, new int[] {1, 2, 3, 12, 7, 87, 46, 20, 18, 95, 79, 89, 98, 161, 165, 88, 169, 174, 99, 100, 17, 162}},
			{"pistons", 0.5F, new int[] {29, 33, 34, 1}},
			{"snow", 0.6F, new int[] {78, 80, 2, 110, 3, 1}},
			{"variants", 0.5F, new int[] {1, 2, 3, 7, 12, 46, 87, 111}},
	};

	/** Item id and highest data of everything a flower pot can hold, 0 for an empty pot. */
	private static final int[][] POT_ITEMS = {{0, 0}, {38, 8}, {37, 0}, {40, 0}, {39, 0}, {6, 5}, {32, 0}, {31, 2}, {81, 0}};

	private final ClientWorld world;
	private final Random random = new Random(189L);
	private final List<Target> targets = new ArrayList<>();
	private final List<BlockState> all = new ArrayList<>();

	private MeshScenes(ClientWorld world) {
		this.world = world;
		for (int id = 16; id < 4096; id++) {
			BlockState state = Block.BLOCK_STATES.fromId(id);
			if (state != null) {
				all.add(state);
			}
		}
	}

	static List<Target> build(ClientWorld world) {
		MeshScenes scenes = new MeshScenes(world);
		scenes.scrambleBiomes();
		scenes.isolated();
		for (float density : new float[] {0.15F, 0.4F, 0.75F}) {
			for (int copy = 0; copy < COPIES; copy++) {
				scenes.fill("fuzz-" + Math.round(density * 100), density, scenes.all);
			}
		}
		for (Object[] family : FAMILIES) {
			List<BlockState> states = scenes.statesOf((int[]) family[2]);
			for (int copy = 0; copy < COPIES; copy++) {
				scenes.fill((String) family[0], (Float) family[1], states);
			}
		}
		return scenes.targets;
	}

	private List<BlockState> statesOf(int[] ids) {
		List<BlockState> states = new ArrayList<>();
		for (int id : ids) {
			for (int meta = 0; meta < 16; meta++) {
				BlockState state = Block.BLOCK_STATES.fromId(id << 4 | meta);
				if (state != null) {
					states.add(state);
				}
			}
		}
		return states;
	}

	private Target claim(String scene) {
		int slot = targets.size();
		int columns = SIDE * SIDE;
		if (slot >= columns * LAYERS.length) {
			throw new IllegalStateException("no section left for scene " + scene);
		}
		int column = slot % columns;
		Target target = new Target(scene, FIRST_COLUMN + column % SIDE, LAYERS[slot / columns], FIRST_COLUMN + column / SIDE);
		targets.add(target);
		return target;
	}

	private void isolated() {
		int next = 0;
		while (next < all.size()) {
			Target target = claim("isolated");
			for (int cell = 0; cell < 512 && next < all.size(); cell++) {
				place(target, (cell & 7) * 2, (cell >> 6) * 2, (cell >> 3 & 7) * 2, all.get(next++));
			}
		}
	}

	private void fill(String scene, float density, List<BlockState> states) {
		Target target = claim(scene);
		for (int cell = 0; cell < 4096; cell++) {
			if (random.nextFloat() < density) {
				place(target, cell & 15, cell >> 8, cell >> 4 & 15, states.get(random.nextInt(states.size())));
			}
		}
	}

	private void place(Target target, int x, int y, int z, BlockState state) {
		BlockPos pos = new BlockPos(target.x * 16 + x, target.y * 16 + y, target.z * 16 + z);
		world.setBlockState(pos, state, CLIENT_ONLY);
		BlockEntity entity = world.getBlockEntity(pos);
		if (entity instanceof FlowerPotBlockEntity) {
			int[] item = POT_ITEMS[random.nextInt(POT_ITEMS.length)];
			((FlowerPotBlockEntity) entity).setFlower(item[0] == 0 ? null : Item.byRawId(item[0]), random.nextInt(item[1] + 1));
		}
	}

	/** Half of the columns get a random biome per 2x2 patch, so tints blend across many borders. */
	private void scrambleBiomes() {
		List<Byte> ids = new ArrayList<>();
		for (Biome biome : Biome.getBiomes()) {
			if (biome != null) {
				ids.add((byte) biome.id);
			}
		}
		for (int cx = 0; cx <= FIRST_COLUMN + SIDE; cx++) {
			for (int cz = FIRST_COLUMN - 1; cz <= FIRST_COLUMN + SIDE; cz++) {
				Chunk chunk = world.getChunk(cx, cz);
				byte[] biomes = new byte[256];
				for (int z = 0; z < 16; z += 2) {
					for (int x = 0; x < 16; x += 2) {
						byte id = ids.get(random.nextInt(ids.size()));
						for (int cell : new int[] {z << 4 | x, z << 4 | x + 1, z + 1 << 4 | x, z + 1 << 4 | x + 1}) {
							biomes[cell] = id;
						}
					}
				}
				chunk.setBiomeArray(biomes);
			}
		}
	}
}
