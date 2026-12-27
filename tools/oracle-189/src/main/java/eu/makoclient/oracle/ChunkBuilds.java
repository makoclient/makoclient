package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;
import static eu.makoclient.oracle.Reflection.method;

import java.util.ArrayList;
import java.util.Collection;
import java.util.List;
import net.minecraft.client.render.BufferBuilder;
import net.minecraft.client.render.WorldRenderer;

/** The client's chunk build threads. */
final class ChunkBuilds {
	private static final int BUILD_THREAD_BUFFERS = 5;
	private static final int LAYER_INTS = 1 << 21;

	private ChunkBuilds() {
	}

	/** The client grows a full chunk buffer too late when liquids fill it, and its build thread then dies. */
	static void widenBuffers(WorldRenderer world) throws ReflectiveOperationException {
		Object builder = field(WorldRenderer.class, "chunkBuilder").get(world);
		method(builder.getClass(), "stop").invoke(builder);
		Object nearThread = field(builder.getClass(), "renderThread").get(builder);
		List<Object> storages = new ArrayList<>((Collection<?>) field(builder.getClass(), "threadBuffers").get(builder));
		storages.add(field(nearThread.getClass(), "buffers").get(nearThread));
		if (storages.size() != BUILD_THREAD_BUFFERS + 1) {
			throw new IllegalStateException("chunk buffers in use");
		}
		for (Object storage : storages) {
			BufferBuilder[] layers = (BufferBuilder[]) field(storage.getClass(), "renderLayers").get(storage);
			for (int i = 0; i < layers.length; i++) {
				layers[i] = new BufferBuilder(LAYER_INTS);
			}
		}
	}

	static boolean idle(WorldRenderer world) throws ReflectiveOperationException {
		return state(world).equals("0 waiting, pC: 000, pU: 0, aB: " + BUILD_THREAD_BUFFERS);
	}

	static String state(WorldRenderer world) throws ReflectiveOperationException {
		Object builder = field(WorldRenderer.class, "chunkBuilder").get(world);
		int waiting = ((Collection<?>) field(WorldRenderer.class, "chunksToRebuild").get(world)).size();
		return waiting + " waiting, " + method(builder.getClass(), "getDebugString").invoke(builder);
	}
}
