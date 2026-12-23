package eu.makoclient.oracle;

import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.WeakHashMap;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.state.CameraRenderState;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.LivingEntity;

/**
 * What the client hands to its renderer for every entity that is not alive: each call's render type,
 * light, overlay, tint and pose. No vertices or texture coordinates: sizes are measured from frames.
 */
public final class DrawRecorder {
	private static final Map<EntityRenderState, Integer> IDS = new WeakHashMap<>();
	private static final Map<Integer, Map<String, Object>> FRAMES = new TreeMap<>();
	private static boolean on;
	private static List<Map<String, Object>> calls;

	private DrawRecorder() {
	}

	static void start(boolean record) {
		on = record;
		FRAMES.clear();
		calls = null;
	}

	public static void extracted(Entity entity, EntityRenderState state) {
		if (on && !(entity instanceof LivingEntity)) {
			IDS.put(state, entity.getId());
		}
	}

	public static void begin(EntityRenderState state, CameraRenderState camera, double x, double y, double z) {
		Integer id = on ? IDS.get(state) : null;
		if (id == null) {
			return;
		}
		calls = new ArrayList<>();
		Map<String, Object> frame = new TreeMap<>();
		frame.put("id", id);
		frame.put("type", BuiltInRegistries.ENTITY_TYPE.getKey(state.entityType).toString());
		frame.put("age", round(state.ageInTicks));
		frame.put("position", List.of(round(state.x), round(state.y), round(state.z)));
		frame.put("from_camera", List.of(round(x), round(y), round(z)));
		frame.put("camera_rotation", List.of(round(camera.orientation.x), round(camera.orientation.y),
				round(camera.orientation.z), round(camera.orientation.w)));
		frame.put("light", state.lightCoords);
		frame.put("shadow_radius", round(state.shadowRadius));
		frame.put("calls", calls);
		FRAMES.put(id, frame);
	}

	public static void end() {
		calls = null;
	}

	public static boolean recording() {
		return calls != null;
	}

	/** One renderer call without a render type of its own (the fire on a burning entity, say). */
	public static void note(String kind, PoseStack pose) {
		Map<String, Object> call = new TreeMap<>();
		call.put("kind", kind);
		call.put("matrix", matrix(pose));
		calls.add(call);
	}

	public static void call(String kind, String type, PoseStack pose, int light, int overlay, int tint) {
		Map<String, Object> call = new TreeMap<>();
		call.put("kind", kind);
		call.put("render_type", type);
		call.put("light", light);
		call.put("overlay", overlay);
		call.put("tint", Integer.toHexString(tint));
		call.put("matrix", matrix(pose));
		calls.add(call);
	}

	static List<Map<String, Object>> take() {
		List<Map<String, Object>> taken = new ArrayList<>(FRAMES.values());
		FRAMES.clear();
		return taken;
	}

	private static List<Double> matrix(PoseStack pose) {
		List<Double> out = new ArrayList<>(16);
		for (float value : pose.last().pose().get(new float[16])) {
			out.add(round(value));
		}
		return out;
	}

	private static double round(double value) {
		return Double.isFinite(value) ? Math.round(value * 1e5) / 1e5 : 0.0;
	}
}
