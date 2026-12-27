package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;

import com.mojang.authlib.GameProfile;
import io.netty.buffer.Unpooled;
import java.awt.image.BufferedImage;
import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import java.util.Map;
import java.util.Random;
import java.util.UUID;
import net.minecraft.block.Block;
import net.minecraft.block.Blocks;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.network.ClientPlayNetworkHandler;
import net.minecraft.client.network.PlayerListEntry;
import net.minecraft.client.render.DownloadedSkinParser;
import net.minecraft.client.render.entity.EntityRenderDispatcher;
import net.minecraft.client.texture.NativeImageBackedTexture;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.decoration.ArmorStandEntity;
import net.minecraft.entity.player.OtherClientPlayerEntity;
import net.minecraft.entity.player.PlayerEntity;
import net.minecraft.entity.projectile.FishingBobberEntity;
import net.minecraft.entity.vehicle.BoatEntity;
import net.minecraft.item.ItemStack;
import net.minecraft.nbt.NbtCompound;
import net.minecraft.nbt.NbtException;
import net.minecraft.nbt.StringNbtReader;
import net.minecraft.scoreboard.Scoreboard;
import net.minecraft.scoreboard.Team;
import net.minecraft.util.Identifier;
import net.minecraft.util.PacketByteBuf;
import net.minecraft.util.math.BlockPos;
import net.minecraft.util.math.MathHelper;
import net.minecraft.world.level.LevelInfo;

/** Draws every player and armour stand of {@link PlayerCases}. See docs/block-mesh-oracle.md. */
final class PlayerProbe {
	private static final double X = 8.5;
	private static final double Y = 200.0;
	private static final double Z = 8.5;
	private static final float[][] ANGLES = {{30.0F, 25.0F}, {195.0F, -20.0F}};
	private static final int AGE = 36;
	private static final int BED = 26;
	private static final int BED_HEAD = 8;
	private static final int SKIN_PARTS = 10;
	private static final String TEAM = "ghosts";
	private static final int[] ALPHAS = {0, 20, 30, 128, 255, 255, 255, 255};
	private static final Identifier CAPE = new Identifier("oracle", "cape");

	private final MinecraftClient mc;
	private final DataOutputStream out;
	private final Easel easel;

	private PlayerProbe(MinecraftClient mc, DataOutputStream out, Easel easel) {
		this.mc = mc;
		this.out = out;
		this.easel = easel;
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		boolean hidden = mc.options.hudHidden;
		Easel.record(mc, file, "MKPLAY01", (out, easel) -> {
			PlayerProbe probe = new PlayerProbe(mc, out, easel);
			probe.textures();
			probe.team();
			for (PlayerCases.Case player : PlayerCases.all()) {
				probe.draw(player);
			}
		});
		mc.options.hudHidden = hidden;
	}

	private static Identifier skin(int index) {
		return new Identifier("oracle", "skin" + index);
	}

	/** Three made-up skins as a server would send them (one with holes, one without, one of the old size) and a cape. */
	private void textures() throws IOException {
		Random random = new Random(189L);
		for (int index = 0; index < 3; index++) {
			BufferedImage raw = noise(random, index == 2 ? 32 : 64, index != 1);
			mc.getTextureManager().loadTexture(skin(index), new NativeImageBackedTexture(new DownloadedSkinParser().parseSkin(raw)));
		}
		mc.getTextureManager().loadTexture(CAPE, new NativeImageBackedTexture(noise(random, 32, false)));
	}

	private BufferedImage noise(Random random, int height, boolean holes) throws IOException {
		BufferedImage image = new BufferedImage(64, height, BufferedImage.TYPE_INT_ARGB);
		out.writeInt(height);
		for (int y = 0; y < height; y++) {
			for (int x = 0; x < 64; x++) {
				int alpha = holes ? ALPHAS[random.nextInt(ALPHAS.length)] : 255;
				int color = alpha << 24 | random.nextInt(1 << 24);
				image.setRGB(x, y, color);
				out.writeInt(color);
			}
		}
		return image;
	}

	private void team() {
		Scoreboard board = mc.world.getScoreboard();
		Team team = board.addTeam(TEAM);
		team.setShowFriendlyInvisibles(true);
		board.addPlayerToTeam(mc.player.getTranslationKey(), TEAM);
	}

	private void draw(PlayerCases.Case look) throws IOException, ReflectiveOperationException, NbtException {
		LivingEntity entity = look.stand ? stand(look) : player(look);
		mc.options.hudHidden = !look.label;
		entity.prevTickX = entity.prevX = entity.x;
		entity.prevTickY = entity.prevY = entity.y;
		entity.prevTickZ = entity.prevZ = entity.z;
		out.writeByte(1);
		out.writeUTF(look.name);
		out.writeBoolean(look.stand);
		out.writeInt(entity.getEntityId());
		out.writeInt(entity.getLightmapCoordinates(1.0F));
		PacketByteBuf data = new PacketByteBuf(Unpooled.buffer());
		entity.getDataTracker().write(data);
		out.writeInt(data.readableBytes());
		out.write(data.array(), 0, data.readableBytes());
		for (ItemStack item : look.items) {
			PacketByteBuf packet = new PacketByteBuf(Unpooled.buffer());
			packet.writeItemStack(item);
			out.writeInt(packet.readableBytes());
			out.write(packet.array(), 0, packet.readableBytes());
		}
		out.writeDouble(entity.x);
		out.writeDouble(entity.y);
		out.writeDouble(entity.z);
		for (float value : new float[] {look.body, look.head - look.body, look.pitch, look.limb, look.amount, AGE + 1.0F, look.swing}) {
			out.writeFloat(value);
		}
		out.writeBoolean(look.hurt || look.death > 0);
		for (int value : new int[] {look.death, look.skin, look.used, look.bed}) {
			out.writeInt(value);
		}
		for (boolean value : new boolean[] {look.slim, look.riding, look.spectator, look.cast, look.label, look.cape}) {
			out.writeBoolean(value);
		}
		if (look.cape) {
			cape((PlayerEntity) entity);
		}
		for (float[] angle : ANGLES) {
			view(entity, angle[0], angle[1]);
		}
		if (look.bed >= 0) {
			mc.world.setBlockState(new BlockPos(X, Y, Z), Blocks.AIR.getDefaultState(), 2);
		}
	}

	/** Writes how far a cape is lifted and swung aside, as CapeFeatureRenderer works it out. */
	private void cape(PlayerEntity player) throws IOException {
		double dx = player.capeX - player.x;
		double dz = player.capeZ - player.z;
		double sin = MathHelper.sin(player.bodyYaw * (float) Math.PI / 180.0F);
		double cos = -MathHelper.cos(player.bodyYaw * (float) Math.PI / 180.0F);
		float drop = MathHelper.clamp((float) (player.capeY - player.y) * 10.0F, -6.0F, 32.0F);
		drop += MathHelper.sin(player.horizontalSpeed * 6.0F) * 32.0F * player.strideDistance;
		float back = Math.max((float) (dx * sin + dz * cos) * 100.0F, 0.0F);
		float side = (float) (dx * cos - dz * sin) * 100.0F;
		out.writeFloat(6.0F + back / 2.0F + drop + (player.isSneaking() ? 25.0F : 0.0F));
		out.writeFloat(side / 2.0F);
	}

	private LivingEntity stand(PlayerCases.Case look) throws NbtException {
		ArmorStandEntity stand = new ArmorStandEntity(mc.world);
		NbtCompound nbt = new NbtCompound();
		stand.writePlayerData(nbt);
		nbt.copyFrom(StringNbtReader.parse(look.nbt));
		stand.fromNbt(nbt);
		for (int slot = 0; slot < look.items.length; slot++) {
			stand.setArmorSlot(slot, look.items[slot]);
		}
		place(stand, look);
		return stand;
	}

	private LivingEntity player(PlayerCases.Case look) throws ReflectiveOperationException {
		UUID id = new UUID(0L, look.slim ? 1L : 2L);
		GameProfile profile = new GameProfile(id, look.ears ? "deadmau5" : "Oracle");
		list(profile, look);
		OtherClientPlayerEntity player = new OtherClientPlayerEntity(mc.world, profile);
		for (int slot = 0; slot < look.items.length; slot++) {
			player.setArmorSlot(slot, look.items[slot]);
		}
		place(player, look);
		player.yaw = player.prevYaw = look.head;
		player.getDataTracker().setProperty(SKIN_PARTS, (byte) look.parts);
		player.setSneaking(look.sneaking);
		// What the first tick does.
		player.field_4009 = 0.0F;
		player.setStuckArrows(look.arrows);
		player.handSwingProgress = player.lastHandSwingProgress = look.swing;
		player.hurtTime = look.hurt ? 5 : 0;
		player.deathTime = look.death;
		if (look.death > 0) {
			player.setHealth(0.0F);
		}
		if (look.ghost) {
			mc.world.getScoreboard().addPlayerToTeam(profile.getName(), TEAM);
			player.setInvisible(true);
		} else if (mc.world.getScoreboard().getPlayerTeam(profile.getName()) != null) {
			mc.world.getScoreboard().clearPlayerTeam(profile.getName());
		}
		if (look.riding) {
			player.vehicle = new BoatEntity(mc.world);
		}
		if (look.cast) {
			player.fishHook = new FishingBobberEntity(mc.world);
		}
		if (look.used > 0) {
			player.setSwimming(true);
			player.setUseItem(look.items[0], look.items[0].getItem().getMaxUseTime(look.items[0]) - look.used);
		}
		if (look.bed >= 0) {
			BlockPos bed = new BlockPos(X, Y, Z);
			mc.world.setBlockState(bed, Block.BLOCK_STATES.fromId(BED << 4 | BED_HEAD | look.bed), 2);
			player.attemptSleep(bed);
		}
		player.capeX = player.prevCapeX = player.x + look.capeAt[0];
		player.capeY = player.prevCapeY = player.y + look.capeAt[1];
		player.capeZ = player.prevCapeZ = player.z + look.capeAt[2];
		player.strideDistance = player.prevStrideDistance = look.stride;
		player.horizontalSpeed = player.prevHorizontalSpeed = look.speed;
		return player;
	}

	private void place(LivingEntity entity, PlayerCases.Case look) {
		entity.refreshPositionAndAngles(X, Y, Z, look.body, look.pitch);
		entity.onGround = true;
		entity.ticksAlive = AGE;
		entity.bodyYaw = entity.prevBodyYaw = look.body;
		entity.headYaw = entity.prevHeadYaw = look.head;
		entity.pitch = entity.prevPitch = look.pitch;
		entity.yaw = entity.prevYaw = look.body;
		entity.field_6750 = look.limb;
		entity.field_6749 = entity.field_6748 = look.amount;
	}

	@SuppressWarnings("unchecked")
	private void list(GameProfile profile, PlayerCases.Case look) throws ReflectiveOperationException {
		PlayerListEntry entry = new PlayerListEntry(profile);
		field(PlayerListEntry.class, "texturesLoaded").set(entry, true);
		field(PlayerListEntry.class, "gameMode").set(entry, look.spectator ? LevelInfo.GameMode.SPECTATOR : LevelInfo.GameMode.SURVIVAL);
		field(PlayerListEntry.class, "getSkinTexture").set(entry, look.skin >= 0 ? skin(look.skin) : null);
		field(PlayerListEntry.class, "getElytraTexture").set(entry, look.cape ? CAPE : null);
		field(PlayerListEntry.class, "model").set(entry, look.slim ? "slim" : "default");
		Object entries = field(ClientPlayNetworkHandler.class, "playerListEntries").get(mc.getNetworkHandler());
		((Map<UUID, PlayerListEntry>) entries).put(profile.getId(), entry);
	}

	private void view(LivingEntity entity, float yaw, float pitch) throws IOException, ReflectiveOperationException {
		double[] centre = {X, Y + 0.95, Z};
		easel.begin(centre, 4.507, yaw, pitch);
		EntityRenderDispatcher dispatcher = mc.getEntityRenderManager();
		dispatcher.updateCamera(mc.world, mc.textRenderer, mc.player, null, mc.options, 1.0F);
		dispatcher.updateCamera(mc.player.x, mc.player.y, mc.player.z);
		easel.smallTextures(false);
		dispatcher.renderEntity(entity, 1.0F);
		easel.smallTextures(true);
		easel.finish();
	}
}
