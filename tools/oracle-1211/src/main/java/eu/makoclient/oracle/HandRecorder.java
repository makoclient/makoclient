package eu.makoclient.oracle;

import com.mojang.blaze3d.vertex.PoseStack;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import net.minecraft.client.Minecraft;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.item.ItemDisplayContext;
import net.minecraft.world.item.ItemStack;

/** The matrix the client puts the first-person item at, frame by frame, before the item's own display transform. */
public final class HandRecorder {
	private static final List<Map<String, Object>> FRAMES = new ArrayList<>();
	private static final List<Map<String, Object>> SCREEN = new ArrayList<>();

	private HandRecorder() {
	}

	public static void frame(LivingEntity entity, ItemStack stack, ItemDisplayContext context, PoseStack pose) {
		if (!context.firstPerson() || FRAMES.size() >= 256) {
			return;
		}
		Map<String, Object> frame = new LinkedHashMap<>();
		frame.put("context", context.name());
		frame.put("item", stack.getItem().toString());
		frame.put("used", entity.getTicksUsingItem());
		frame.put("partial", Minecraft.getInstance().getDeltaTracker().getGameTimeDeltaPartialTick(false));
		frame.put("matrix", columns(pose));
		FRAMES.add(frame);
	}

	/** An item that no entity draws: the one that flies up when it saves the player. The matrix holds its display transform. */
	public static void screen(String sprite, PoseStack pose, int light) {
		if (SCREEN.size() >= 256) {
			return;
		}
		Map<String, Object> frame = new LinkedHashMap<>();
		frame.put("sprite", sprite);
		frame.put("light", light);
		frame.put("partial", Minecraft.getInstance().getDeltaTracker().getGameTimeDeltaPartialTick(false));
		frame.put("matrix", columns(pose));
		SCREEN.add(frame);
	}

	static List<Map<String, Object>> takeScreen() {
		List<Map<String, Object>> taken = new ArrayList<>(SCREEN);
		SCREEN.clear();
		return taken;
	}

	private static List<Float> columns(PoseStack pose) {
		float[] matrix = pose.last().pose().get(new float[16]);
		List<Float> columns = new ArrayList<>(16);
		for (float value : matrix) {
			columns.add(value);
		}
		return columns;
	}

	static List<Map<String, Object>> take() {
		List<Map<String, Object>> taken = new ArrayList<>(FRAMES);
		FRAMES.clear();
		return taken;
	}
}
