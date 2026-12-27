package eu.makoclient.oracle;

import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.sound.SoundCategory;
import net.minecraft.entity.player.ServerPlayerEntity;
import net.minecraft.server.MinecraftServer;
import net.minecraft.world.chunk.Chunk;
import net.minecraft.world.chunk.ChunkSection;
import net.minecraft.world.level.LevelGeneratorType;
import net.minecraft.world.level.LevelInfo;

/**
 * Records what the real client draws for blocks: the world data, every block's vertices under several video
 * settings and the texture atlas with its mip levels. Runs once, then stops the client. See docs/block-mesh-oracle.md.
 */
public final class MeshProbe {
	private static final String OUT = System.getProperty("mako.mesh.out");
	/** "objects" leaves out the chunks. */
	private static final String ONLY = System.getProperty("mako.mesh.only", "");
	private static final String WORLD = "mako-mesh-oracle";
	private static final long SEED = 189L;
	/** Reaches one chunk past what any view of PixelProbe shows. */
	private static final int RADIUS = 8;
	private static final int TERRAIN_FROM = -2;
	private static final int TERRAIN_TO = 1;
	private static final int TERRAIN_SECTIONS = 9;
	private static final int SETTLE_TICKS = 100;

	private enum Phase { BOOT, JOIN, SETTLE, DONE }

	private static Phase phase = Phase.BOOT;
	private static int settled;

	private MeshProbe() {
	}

	public static void beforeTick(MinecraftClient mc) {
		if (OUT == null) {
			return;
		}
		switch (phase) {
			case BOOT:
				if (mc.world == null && mc.currentScreen != null) {
					boot(mc);
				}
				break;
			case JOIN:
				if (mc.player != null && mc.world != null && !mc.getServer().getPlayerManager().getPlayers().isEmpty()) {
					MinecraftServer server = mc.getServer();
					server.submit(() -> {
						ServerPlayerEntity player = server.getPlayerManager().getPlayers().get(0);
						player.setGameMode(LevelInfo.GameMode.SPECTATOR);
						player.networkHandler.requestTeleport(0.5, 120.0, 0.5, 0.0F, 0.0F);
					});
					phase = Phase.SETTLE;
				}
				break;
			case SETTLE:
				settled = loaded(mc) ? settled + 1 : 0;
				if (settled >= SETTLE_TICKS) {
					if (!ONLY.equals("objects")) {
						chunks(mc);
					}
					objects(mc);
					phase = Phase.DONE;
					mc.scheduleStop();
				}
				break;
			default:
				break;
		}
	}

	private static void boot(MinecraftClient mc) {
		mc.options.pauseOnLostFocus = false;
		mc.options.viewDistance = RADIUS + 3;
		mc.options.setSoundVolume(SoundCategory.MASTER, 0.0F);
		Oracle.deleteTree(new File(mc.runDirectory, "saves/" + WORLD));
		mc.startIntegratedServer(WORLD, WORLD, new LevelInfo(SEED, LevelInfo.GameMode.CREATIVE, true, false, LevelGeneratorType.DEFAULT));
		phase = Phase.JOIN;
	}

	private static boolean loaded(MinecraftClient mc) {
		for (int cx = -RADIUS - 1; cx <= RADIUS + 1; cx++) {
			for (int cz = -RADIUS - 1; cz <= RADIUS + 1; cz++) {
				if (mc.world.getChunk(cx, cz).isEmpty()) {
					return false;
				}
			}
		}
		return true;
	}

	private static List<MeshScenes.Target> terrain(MinecraftClient mc) {
		List<MeshScenes.Target> targets = new ArrayList<>();
		for (int cx = TERRAIN_FROM; cx <= TERRAIN_TO; cx++) {
			for (int cz = TERRAIN_FROM; cz <= TERRAIN_TO; cz++) {
				Chunk chunk = mc.world.getChunk(cx, cz);
				for (int y = 0; y < TERRAIN_SECTIONS; y++) {
					ChunkSection section = chunk.getBlockStorage()[y];
					if (section != null && !section.isEmpty()) {
						targets.add(new MeshScenes.Target("terrain", cx, y, cz));
					}
				}
			}
		}
		return targets;
	}

	private static void objects(MinecraftClient mc) {
		try {
			TileProbe.record(mc, new File(OUT + ".tiles.gz"));
			MovingProbe.record(mc, new File(OUT + ".moving.gz"));
			ExtraProbe.record(mc, new File(OUT + ".extra.gz"));
			MotionProbe.record(mc, new File(OUT + ".motion.gz"));
			CameraProbe.record(mc, new File(OUT + ".camera.gz"));
			SkyProbe.record(mc, new File(OUT + ".skies.gz"));
			SpawnProbe.record(mc, new File(OUT + ".spawns.gz"));
			MobProbe.record(mc, new File(OUT + ".mobs.gz"));
			ObjectProbe.record(mc, new File(OUT + ".objects.gz"));
			PlayerProbe.record(mc, new File(OUT + ".players.gz"));
			MenuProbe.record(mc, new File(OUT + ".menus.gz"));
			ObjectProbe.recordAtlas(mc, new File(OUT + ".atlas.txt"));
		} catch (IOException | ReflectiveOperationException e) {
			throw new IllegalStateException(e);
		}
	}

	private static void chunks(MinecraftClient mc) {
		List<MeshScenes.Target> terrain = terrain(mc);
		List<MeshScenes.Target> scenes = MeshScenes.build(mc.world);
		File target = new File(OUT);
		target.getAbsoluteFile().getParentFile().mkdirs();
		File partial = new File(OUT + ".part");
		try (MeshWriter writer = new MeshWriter(mc, partial)) {
			writer.atlas();
			writer.columns(RADIUS);
			writer.meshes(terrain, true, 2, true);
			writer.meshes(scenes, true, 2, true);
			writer.meshes(scenes, false, 2, true);
			writer.meshes(scenes, true, 1, true);
			writer.meshes(scenes, true, 0, true);
			writer.meshes(scenes, true, 2, false);
			writer.end();
			BlockTraits.write(new File(OUT + ".blocks.tsv"));
			PixelProbe.record(mc, scenes, new File(OUT + ".pixels.gz"));
		} catch (IOException e) {
			throw new IllegalStateException(e);
		}
		target.delete();
		if (!partial.renameTo(target)) {
			throw new IllegalStateException("cannot rename " + partial);
		}
		System.out.println("[mako-oracle] block meshes of " + terrain.size() + " terrain and " + scenes.size() + " scene sections written to " + target);
	}
}
