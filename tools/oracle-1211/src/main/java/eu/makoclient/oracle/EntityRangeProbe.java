package eu.makoclient.oracle;

import java.lang.reflect.Method;
import java.util.LinkedHashMap;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.client.player.RemotePlayer;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.entity.AgeableMob;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntitySpawnReason;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.phys.AABB;

/**
 * Asks the real client from which distance on it no longer draws an entity: for every type, the
 * largest distance at which its own "is it near enough" question says yes, found by bisection.
 */
final class EntityRangeProbe {
	private EntityRangeProbe() {
	}

	static Map<String, Object> run(Minecraft mc) {
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("render_distance", mc.options.renderDistance().get());
		out.put("entity_distance", mc.options.entityDistanceScaling().get());
		Method near;
		try {
			near = Entity.class.getMethod("shouldRenderAtSqrDistance", double.class);
		} catch (NoSuchMethodException e) {
			throw new IllegalStateException("no distance question on Entity", e);
		}
		Map<String, Object> ranges = new LinkedHashMap<>();
		for (EntityType<?> type : BuiltInRegistries.ENTITY_TYPE) {
			String name = BuiltInRegistries.ENTITY_TYPE.getKey(type).getPath();
			// What is asked about a player is another one, not the own.
			Entity entity = name.equals("player")
				? new RemotePlayer(mc.level, mc.player.getGameProfile())
				: type.create(mc.level, EntitySpawnReason.COMMAND);
			if (entity == null) {
				ranges.put(name, null);
				continue;
			}
			ranges.put(name, measure(near, entity));
			if (entity instanceof AgeableMob mob) {
				mob.setBaby(true);
				mob.refreshDimensions();
				ranges.put(name + "|baby", measure(near, mob));
			}
		}
		out.put("ranges", ranges);
		return out;
	}

	private static Map<String, Object> measure(Method near, Entity entity) {
		AABB box = entity.getBoundingBox();
		Map<String, Object> entry = new LinkedHashMap<>();
		entry.put("width", box.maxX - box.minX);
		entry.put("height", box.maxY - box.minY);
		entry.put("depth", box.maxZ - box.minZ);
		double low = 0.0;
		double high = 100_000.0;
		try {
			if ((Boolean) near.invoke(entity, high * high)) {
				entry.put("range", "always");
				return entry;
			}
			for (int i = 0; i < 60; i++) {
				double middle = (low + high) / 2.0;
				if ((Boolean) near.invoke(entity, middle * middle)) {
					low = middle;
				} else {
					high = middle;
				}
			}
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot ask " + entity, e);
		}
		entry.put("range", low);
		return entry;
	}
}
