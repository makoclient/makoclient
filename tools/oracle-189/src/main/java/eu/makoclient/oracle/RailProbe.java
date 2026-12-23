package eu.makoclient.oracle;

import java.io.DataOutputStream;
import java.io.IOException;
import net.minecraft.block.Block;
import net.minecraft.client.MinecraftClient;
import net.minecraft.entity.Entity;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.vehicle.AbstractMinecartEntity;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.Vec3d;

final class RailProbe {
	private RailProbe() {
	}

	/** Where carts lie on each shape of rail. */
	static void record(MinecraftClient mc, DataOutputStream out) throws IOException {
		Entity cart = EntityType.createInstanceFromName("MinecartRideable", mc.world);
		for (int meta = 0; meta < 10; meta++) {
			BlockPos at = new BlockPos(8, 200, 8);
			mc.world.setBlockState(at, Block.getById(66).stateFromData(meta), 2);
			for (int i = 0; i < 25; i++) {
				double x = 8.1 + i % 5 * 0.2;
				double z = 8.1 + i / 5 * 0.2;
				Vec3d middle = ((AbstractMinecartEntity) cart).snapPositionToRail(x, 200.3, z);
				Vec3d front = ((AbstractMinecartEntity) cart).snapPositionToRailWithOffset(x, 200.3, z, 0.3F);
				Vec3d back = ((AbstractMinecartEntity) cart).snapPositionToRailWithOffset(x, 200.3, z, -0.3F);
				front = front == null ? middle : front;
				back = back == null ? middle : back;
				Vec3d way = back.add(-front.x, -front.y, -front.z).normalize();
				double[] row = {x, z, middle.x, (front.y + back.y) / 2.0, middle.z, Math.atan2(way.z, way.x) * 180.0 / Math.PI, Math.atan(way.y) * 73.0};
				for (double value : row) {
					out.writeDouble(value);
				}
			}
			mc.world.setBlockState(at, Block.getById(0).getDefaultState(), 2);
		}
	}
}
