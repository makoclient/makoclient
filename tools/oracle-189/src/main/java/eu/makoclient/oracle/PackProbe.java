package eu.makoclient.oracle;

import com.google.gson.GsonBuilder;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStreamReader;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.Callable;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.model.json.BlockModel;
import net.minecraft.client.render.model.json.ModelVariantMap;
import net.minecraft.client.resource.AnimationMetadata;
import net.minecraft.client.resource.ResourcePackLoader;
import net.minecraft.resource.ResourceImpl;
import net.minecraft.util.Identifier;

/**
 * What the real client makes of the packs and files of tools/pack-probe-cases.py, which the scenario folder's during.sh
 * writes before the client starts.
 */
final class PackProbe {
	private PackProbe() {
	}

	static void record(MinecraftClient mc, File outDir) {
		File texts = new File(outDir, "pack-probe");
		if (!texts.isDirectory()) {
			return;
		}
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("version", "1.8.9");
		out.put("packs", packs(mc));
		ResourcePackLoader loader = mc.getResourcePackLoader();
		out.put("files", Arrays.asList(
				files(texts, "pack", bytes -> null),
				files(texts, "animation", bytes -> {
					AnimationMetadata animation = new ResourceImpl("probe", new Identifier("probe"),
							new ByteArrayInputStream(new byte[0]), new ByteArrayInputStream(bytes), loader.metadataSerializer)
							.getMetadata("animation");
					if (animation == null) {
						return "no section";
					}
					Map<String, Object> read = new LinkedHashMap<>();
					read.put("time", animation.getTime());
					read.put("interpolate", animation.shouldInterpolate());
					List<Integer> frames = new ArrayList<>();
					List<Integer> times = new ArrayList<>();
					for (int i = 0; i < animation.getMetadataListSize(); i++) {
						frames.add(animation.getIndex(i));
						times.add(animation.getTime(i));
					}
					read.put("frames", frames);
					read.put("times", times);
					return read;
				}),
				files(texts, "model", bytes -> {
					BlockModel model = BlockModel.getFromReader(
							new InputStreamReader(new ByteArrayInputStream(bytes), StandardCharsets.UTF_8));
					Field textures = BlockModel.class.getDeclaredField("textureMap");
					textures.setAccessible(true);
					Map<String, Object> read = new LinkedHashMap<>();
					read.put("ao", model.hasAmbientOcclusion());
					read.put("textures", new TreeMap<>((Map<?, ?>) textures.get(model)));
					return read;
				}),
				files(texts, "blockstate", bytes -> {
					ModelVariantMap states = ModelVariantMap.fromReader(
							new InputStreamReader(new ByteArrayInputStream(bytes), StandardCharsets.UTF_8));
					return states.getVariant("normal") != null;
				})));
		try {
			String json = new GsonBuilder().disableHtmlEscaping().serializeNulls().create().toJson(out);
			Files.write(new File(outDir, "pack-probe.json").toPath(), ascii(json).getBytes(StandardCharsets.US_ASCII));
		} catch (IOException e) {
			throw new IllegalStateException(e);
		}
		System.out.println("[mako-oracle] pack probe written");
	}

	/** Half a surrogate pair has no bytes in UTF-8, so everything beyond ASCII is written as an escape. */
	private static String ascii(String json) {
		StringBuilder out = new StringBuilder();
		for (char c : json.toCharArray()) {
			out.append(c < 127 ? String.valueOf(c) : String.format("\\u%04x", (int) c));
		}
		return out.toString();
	}

	/** The list of the resource pack screen. */
	private static Map<String, Object> packs(MinecraftClient mc) {
		ResourcePackLoader loader = mc.getResourcePackLoader();
		loader.initResourcePacks();
		Map<String, Object> shown = new TreeMap<>();
		for (ResourcePackLoader.Entry entry : loader.getAvailableResourcePacks()) {
			shown.put(entry.getName(), result(() -> {
				Map<String, Object> read = new LinkedHashMap<>();
				read.put("description", entry.getDescription());
				read.put("format", entry.getFormat());
				return read;
			}));
		}
		Map<String, Object> all = new TreeMap<>();
		for (String name : loader.getResourcePackDir().list()) {
			all.put(name, shown.get(name));
		}
		return all;
	}

	private interface Read {
		Object of(byte[] bytes) throws Exception;
	}

	private static Map<String, Object> files(File texts, String kind, Read read) {
		File[] files = new File(texts, kind).listFiles();
		Arrays.sort(files);
		List<Object> cases = new ArrayList<>();
		for (File file : files) {
			Map<String, Object> one = new LinkedHashMap<>();
			one.put("name", file.getName());
			try {
				byte[] bytes = Files.readAllBytes(file.toPath());
				one.put("bytes", new String(bytes, StandardCharsets.ISO_8859_1));
				if (!kind.equals("pack")) {
					one.put("read", result(() -> read.of(bytes)));
				}
			} catch (IOException e) {
				throw new IllegalStateException(e);
			}
			cases.add(one);
		}
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("kind", kind);
		out.put("cases", cases);
		return out;
	}

	private static Object result(Callable<Object> read) {
		try {
			return read.call();
		} catch (Exception | StackOverflowError e) {
			Map<String, Object> error = new LinkedHashMap<>();
			error.put("error", e.getClass().getSimpleName());
			return error;
		}
	}
}
