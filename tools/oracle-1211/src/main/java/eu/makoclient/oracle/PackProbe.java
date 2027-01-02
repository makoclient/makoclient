package eu.makoclient.oracle;

import com.google.gson.GsonBuilder;
import java.io.ByteArrayInputStream;
import java.io.File;
import java.io.IOException;
import java.io.InputStreamReader;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Optional;
import java.util.TreeMap;
import java.util.concurrent.Callable;
import net.minecraft.client.Minecraft;
import net.minecraft.client.renderer.block.model.BlockModel;
import net.minecraft.client.resources.language.ClientLanguage;
import net.minecraft.client.resources.metadata.animation.AnimationFrame;
import net.minecraft.client.resources.metadata.animation.AnimationMetadataSection;
import net.minecraft.locale.Language;
import net.minecraft.server.packs.PackResources;
import net.minecraft.server.packs.PackType;
import net.minecraft.server.packs.repository.Pack;
import net.minecraft.server.packs.repository.PackRepository;
import net.minecraft.server.packs.resources.MultiPackResourceManager;
import net.minecraft.server.packs.resources.ResourceMetadata;

/**
 * What the real client makes of the packs and files of tools/pack-probe-cases.py, which the scenario folder's during.sh
 * writes before the client starts.
 */
final class PackProbe {
	private static boolean done;

	private PackProbe() {
	}

	/** True once the answers are written, or when this run asks for none. */
	static boolean done(Minecraft mc, File outDir) {
		File texts = new File(outDir, "pack-probe");
		if (done || !texts.isDirectory()) {
			return true;
		}
		done = true;
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("version", "1.21.11");
		out.put("packs", packs(mc));
		out.put("words", words(mc));
		out.put("files", List.of(
				files(texts, "pack", bytes -> null),
				files(texts, "animation", bytes -> {
					Optional<AnimationMetadataSection> section = ResourceMetadata
							.fromJsonStream(new ByteArrayInputStream(bytes)).getSection(AnimationMetadataSection.TYPE);
					if (section.isEmpty()) {
						return "no section";
					}
					AnimationMetadataSection animation = section.get();
					Map<String, Object> read = new LinkedHashMap<>();
					read.put("time", animation.defaultFrameTime());
					read.put("interpolate", animation.interpolatedFrames());
					List<Integer> frames = new ArrayList<>();
					List<Integer> times = new ArrayList<>();
					for (AnimationFrame frame : animation.frames().orElse(List.of())) {
						frames.add(frame.index());
						times.add(frame.timeOr(animation.defaultFrameTime()));
					}
					read.put("frames", frames);
					read.put("times", times);
					return read;
				}),
				files(texts, "model", bytes -> {
					BlockModel model = BlockModel.fromStream(
							new InputStreamReader(new ByteArrayInputStream(bytes), StandardCharsets.UTF_8));
					Map<String, Object> read = new LinkedHashMap<>();
					read.put("ao", model.ambientOcclusion());
					read.put("textures", new TreeMap<>(model.textureSlots().values()).keySet());
					return read;
				}),
				files(texts, "lang", bytes -> {
					Map<String, String> read = new TreeMap<>();
					Language.loadFromJson(new ByteArrayInputStream(bytes), read::put);
					return read;
				})));
		try {
			String json = new GsonBuilder().disableHtmlEscaping().serializeNulls().create().toJson(out);
			Files.write(new File(outDir, "pack-probe.json").toPath(), ascii(json).getBytes(StandardCharsets.US_ASCII));
		} catch (IOException e) {
			throw new IllegalStateException(e);
		}
		System.out.println("[mako-oracle] pack probe written");
		return true;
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
	private static Map<String, Object> packs(Minecraft mc) {
		PackRepository repository = mc.getResourcePackRepository();
		repository.reload();
		Map<String, Object> all = new TreeMap<>();
		for (String name : mc.gameDirectory.toPath().resolve("resourcepacks").toFile().list()) {
			Pack pack = repository.getPack("file/" + name);
			all.put(name, pack == null ? null : result(() -> {
				Map<String, Object> read = new LinkedHashMap<>();
				read.put("description", pack.getDescription().getString());
				read.put("fits", pack.getCompatibility().name());
				return read;
			}));
		}
		return all;
	}

	/** The texts with one pack's language file over the game's own. */
	private static Map<String, Object> words(Minecraft mc) {
		PackRepository repository = mc.getResourcePackRepository();
		Map<String, Object> all = new TreeMap<>();
		for (String id : repository.getAvailableIds()) {
			if (!id.startsWith("file/words_")) {
				continue;
			}
			all.put(id.substring("file/".length()), result(() -> {
				List<PackResources> packs = List.of(repository.getPack("vanilla").open(), repository.getPack(id).open());
				try (MultiPackResourceManager manager = new MultiPackResourceManager(PackType.CLIENT_RESOURCES, packs)) {
					ClientLanguage language = ClientLanguage.loadFrom(manager, List.of("en_us"), false);
					Map<String, String> read = new TreeMap<>();
					for (String key : List.of("gui.done", "gui.cancel", "gui.back", "probe.word")) {
						read.put(key, language.getOrDefault(key, "(missing)"));
					}
					return read;
				}
			}));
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
