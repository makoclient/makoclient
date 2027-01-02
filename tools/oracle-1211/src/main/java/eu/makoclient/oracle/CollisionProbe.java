package eu.makoclient.oracle;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.core.BlockPos;
import net.minecraft.tags.BlockTags;
import net.minecraft.world.level.EmptyBlockGetter;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.shapes.CollisionContext;

/**
 * What a player walks on and bumps into, for every block state: its collision boxes at the origin, its
 * friction, speed and jump factors, and whether it can be climbed. States that follow each other with the
 * same answer are written as one run.
 */
final class CollisionProbe {
	private CollisionProbe() {
	}

	static Map<String, Object> run() {
		Map<String, Integer> shapes = new LinkedHashMap<>();
		List<String> runs = new ArrayList<>();
		String last = null;
		int first = 0;
		int previous = -1;
		for (BlockState state : Block.BLOCK_STATE_REGISTRY) {
			StringBuilder boxes = new StringBuilder();
			for (AABB box : state.getCollisionShape(EmptyBlockGetter.INSTANCE, BlockPos.ZERO, CollisionContext.empty())
					.toAabbs()) {
				boxes.append(box.minX).append(',').append(box.minY).append(',').append(box.minZ).append(',')
						.append(box.maxX).append(',').append(box.maxY).append(',').append(box.maxZ).append(';');
			}
			Block block = state.getBlock();
			String answer = shapes.computeIfAbsent(boxes.toString(), k -> shapes.size()) + " " + block.getFriction()
					+ " " + block.getSpeedFactor() + " " + block.getJumpFactor() + " "
					+ (state.is(BlockTags.CLIMBABLE) ? 1 : 0);
			int id = Block.getId(state);
			if (!answer.equals(last) || id != previous + 1) {
				if (last != null) {
					runs.add(first + " " + previous + " " + last);
				}
				last = answer;
				first = id;
			}
			previous = id;
		}
		runs.add(first + " " + previous + " " + last);
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("shapes", new ArrayList<>(shapes.keySet()));
		out.put("runs", runs);
		return out;
	}
}
