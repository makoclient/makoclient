package eu.makoclient.oracle;

import com.google.gson.Gson;
import com.google.gson.GsonBuilder;
import com.mojang.authlib.GameProfile;
import eu.makoclient.oracle.mixin.LocalPlayerAccessor;
import eu.makoclient.oracle.mixin.MultiPlayerGameModeAccessor;
import io.netty.buffer.Unpooled;
import java.io.File;
import java.io.IOException;
import java.io.Reader;
import java.io.Writer;
import java.lang.reflect.Field;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.UUID;
import java.util.concurrent.CopyOnWriteArrayList;
import net.minecraft.client.KeyMapping;
import net.minecraft.client.Minecraft;
import net.minecraft.client.Options;
import net.minecraft.client.gui.screens.inventory.AbstractSignEditScreen;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.client.player.RemotePlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Holder;
import net.minecraft.core.HolderLookup;
import net.minecraft.core.RegistryAccess;
import net.minecraft.core.registries.BuiltInRegistries;
import net.minecraft.core.registries.Registries;
import net.minecraft.network.FriendlyByteBuf;
import net.minecraft.network.RegistryFriendlyByteBuf;
import net.minecraft.network.codec.StreamCodec;
import net.minecraft.network.protocol.Packet;
import net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket;
import net.minecraft.network.protocol.game.ClientboundSetHeldSlotPacket;
import net.minecraft.network.protocol.game.ServerboundClientCommandPacket;
import net.minecraft.network.protocol.game.ServerboundContainerClickPacket;
import net.minecraft.network.protocol.game.ServerboundContainerClosePacket;
import net.minecraft.network.protocol.game.ServerboundInteractPacket;
import net.minecraft.network.protocol.game.ServerboundMovePlayerPacket;
import net.minecraft.network.protocol.game.ServerboundMoveVehiclePacket;
import net.minecraft.network.protocol.game.ServerboundPlayerAbilitiesPacket;
import net.minecraft.network.protocol.game.ServerboundPlayerActionPacket;
import net.minecraft.network.protocol.game.ServerboundPlayerCommandPacket;
import net.minecraft.network.protocol.game.ServerboundPlayerInputPacket;
import net.minecraft.network.protocol.game.ServerboundSetCarriedItemPacket;
import net.minecraft.network.protocol.game.ServerboundSetCreativeModeSlotPacket;
import net.minecraft.network.protocol.game.ServerboundSwingPacket;
import net.minecraft.network.protocol.game.ServerboundUseItemOnPacket;
import net.minecraft.network.protocol.game.ServerboundUseItemPacket;
import net.minecraft.resources.Identifier;
import net.minecraft.resources.ResourceKey;
import net.minecraft.client.server.IntegratedServer;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.server.level.ServerPlayer;
import net.minecraft.sounds.SoundSource;
import net.minecraft.world.Difficulty;
import net.minecraft.world.effect.MobEffect;
import net.minecraft.world.effect.MobEffectInstance;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.entity.EntitySpawnReason;
import net.minecraft.world.entity.EntityType;
import net.minecraft.world.entity.EquipmentSlot;
import net.minecraft.world.entity.LivingEntity;
import net.minecraft.world.entity.Mob;
import net.minecraft.world.entity.Pose;
import net.minecraft.world.entity.ai.attributes.Attribute;
import net.minecraft.world.entity.ai.attributes.AttributeInstance;
import net.minecraft.world.entity.ai.attributes.AttributeModifier;
import net.minecraft.world.entity.ai.attributes.Attributes;
import net.minecraft.world.entity.player.Abilities;
import net.minecraft.world.flag.FeatureFlags;
import net.minecraft.world.item.Item;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.enchantment.Enchantment;
import net.minecraft.world.level.GameType;
import net.minecraft.world.level.LevelSettings;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.block.state.properties.Property;
import net.minecraft.world.level.dimension.BuiltinDimensionTypes;
import net.minecraft.world.level.dimension.LevelStem;
import net.minecraft.world.level.levelgen.WorldDimensions;
import net.minecraft.world.level.gamerules.GameRules;
import net.minecraft.world.level.levelgen.FlatLevelSource;
import net.minecraft.world.level.levelgen.WorldOptions;
import net.minecraft.world.level.levelgen.flat.FlatLevelGeneratorPreset;
import net.minecraft.world.level.levelgen.flat.FlatLevelGeneratorPresets;
import net.minecraft.world.level.levelgen.flat.FlatLevelGeneratorSettings;
import net.minecraft.world.level.WorldDataConfiguration;
import net.minecraft.world.phys.AABB;
import net.minecraft.world.phys.Vec3;

public final class Oracle {
	private static final Oracle INSTANCE = new Oracle();
	private static final String WORLD = "mako-oracle";
	private static final int MAX_WAIT_TICKS = 400;
	private static final int FIRST_ENTITY_ID = 90000;

	private enum Phase { BOOT, WAIT_WORLD, SETUP, WAIT_SETUP, SETTLE, RUN, DONE }

	private final Gson gson = new GsonBuilder().disableHtmlEscaping().create();
	private final List<File> scenarioFiles = new ArrayList<>();
	private final File outDir;
	private final boolean enabled;

	private Phase phase = Phase.BOOT;
	private int index = -1;
	private Scenario scenario;
	private Scenario previous;
	private int waited;
	private int settled;
	private int tick;
	private List<Map<String, Object>> trace;
	private Input current;
	private float yaw;
	private float pitch;
	private List<Map<String, Object>> packets = new ArrayList<>();
	private boolean capturing;
	private final List<Entity> targets = new ArrayList<>();
	private Entity mounted;
	private GameType modeNow = GameType.SURVIVAL;
	private boolean abilitiesTouched;
	private final List<Object[]> modifiersAdded = new ArrayList<>();
	private ItemStack lastHeld;
	private final List<Entity> serverMobs = new CopyOnWriteArrayList<>();
	private Vec3 motionAfterPacket;

	public static Oracle get() {
		return INSTANCE;
	}

	private Oracle() {
		String scenarios = System.getProperty("mako.oracle.scenarios");
		String out = System.getProperty("mako.oracle.out");
		enabled = scenarios != null && out != null;
		outDir = out == null ? null : new File(out);
		if (enabled) {
			File[] files = new File(scenarios).listFiles((dir, name) -> name.endsWith(".json"));
			if (files == null) {
				throw new IllegalStateException("no scenario directory: " + scenarios);
			}
			Arrays.sort(files);
			scenarioFiles.addAll(Arrays.asList(files));
			outDir.mkdirs();
			log("loaded " + scenarioFiles.size() + " scenarios");
		}
	}

	public void beforeTick(Minecraft mc) {
		if (!enabled) {
			return;
		}
		switch (phase) {
			case BOOT:
				boot(mc);
				break;
			case WAIT_WORLD:
				if (mc.player != null && mc.level != null && serverPlayer(mc) != null) {
					IntegratedServer server = mc.getSingleplayerServer();
					server.execute(() -> {
						ServerLevel overworld = server.overworld();
						overworld.getGameRules().set(GameRules.SPAWN_MOBS, false, server);
						overworld.getGameRules().set(GameRules.ADVANCE_TIME, false, server);
						overworld.setDayTime(6000L);
					});
					next(mc);
				}
				break;
			case SETUP:
				setup(mc);
				break;
			case SETTLE:
				pinRotation(mc);
				break;
			case RUN:
				runEvents(mc);
				applyInput(mc, scenario.inputAt(tick));
				capturing = true;
				break;
			default:
				releaseKeys(mc);
				break;
		}
	}

	public void afterTick(Minecraft mc) {
		if (!enabled) {
			return;
		}
		switch (phase) {
			case WAIT_SETUP:
				clearServerEntities(mc);
				if (++waited > MAX_WAIT_TICKS) {
					fail(mc, "scenario setup did not reach the client");
				} else if (setupVisible(mc)) {
					phase = Phase.SETTLE;
					settled = 0;
					yaw = scenario.start.yaw;
					pitch = scenario.start.pitch;
					pinRotation(mc);
					spawnTargets(mc);
					spawnMount(mc);
				}
				break;
			case SETTLE:
				clearServerEntities(mc);
				if (removeStrayClientEntities(mc)) {
					log("a late entity reached the client during setup of " + scenario.name + ", setting up again");
					setup(mc);
				} else if (++settled >= scenario.settle) {
					trace = new ArrayList<>();
					Map<String, Object> initial = snapshot(mc.player, -1);
					AABB bounds = mc.player.getBoundingBox();
					initial.put("bounds", Arrays.asList(bits(bounds.minX), bits(bounds.minY), bits(bounds.minZ),
							bits(bounds.maxX), bits(bounds.maxY), bits(bounds.maxZ)));
					LocalPlayerAccessor sent = (LocalPlayerAccessor) mc.player;
					Map<String, Object> last = new LinkedHashMap<>();
					last.put("x", bits(sent.makoLastX()));
					last.put("y", bits(sent.makoLastY()));
					last.put("z", bits(sent.makoLastZ()));
					last.put("yaw", Integer.toHexString(Float.floatToRawIntBits(sent.makoLastYaw())));
					last.put("pitch", Integer.toHexString(Float.floatToRawIntBits(sent.makoLastPitch())));
					last.put("ticks_since_position", sent.makoTicksSincePosition());
					last.put("sprinting", sent.makoLastSprinting());
					last.put("sneaking", sent.makoLastSneaking());
					last.put("on_ground", sent.makoLastOnGround());
					last.put("horizontal_collision", sent.makoLastHorizontalCollision());
					last.put("input", inputBits(sent.makoLastInput()));
					initial.put("last_sent", last);
					initial.put("entity_id", mc.player.getId());
					if (mounted != null) {
						initial.put("vehicle", vehicleState(mounted));
					}
					initial.put("effects", effectsState(mc.player));
					initial.put("attributes", attributesState(mc.player, false));
					initial.put("abilities", abilitiesState(mc.player));
					trace.add(initial);
					lastHeld = mc.player.getInventory().getSelectedItem();
					tick = 0;
					packets = new ArrayList<>();
					capturing = true;
					phase = Phase.RUN;
				}
				break;
			case RUN:
				if (!mc.player.isAlive()) {
					fail(mc, "player died");
					break;
				}
				capturing = false;
				Map<String, Object> state = snapshot(mc.player, tick);
				state.put("packets", packets);
				if (mc.screen instanceof AbstractSignEditScreen) {
					state.put("sign_editor", true);
				}
				if (scenario.combat) {
					combatState(mc, state);
				}
				if (scenario.probe.length > 0) {
					List<String> probed = new ArrayList<>();
					for (int[] at : scenario.probe) {
						probed.add(stateId(mc.level.getBlockState(new BlockPos(at[0], at[1], at[2]))));
					}
					state.put("probe", probed);
				}
				if (scenario.usesItems()) {
					ItemStack stack = mc.player.getInventory().getSelectedItem();
					Map<String, Object> held = new LinkedHashMap<>();
					held.put("item", stack.isEmpty() ? null : itemId(stack.getItem()));
					held.put("count", stack.isEmpty() ? 0 : stack.getCount());
					state.put("held", held);
					state.put("using", mc.player.isUsingItem());
					state.put("use_ticks", mc.player.getTicksUsingItem());
					state.put("food", mc.player.getFoodData().getFoodLevel());
				}
				if (mounted != null) {
					state.put("vehicle", vehicleState(mounted));
				}
				if (scenario.recordTargets) {
					List<Map<String, Object>> states = new ArrayList<>();
					for (Entity target : targets) {
						states.add(vehicleState(target));
					}
					state.put("targets", states);
				}
				if (!scenario.events.isEmpty()) {
					ItemStack held = mc.player.getInventory().getSelectedItem();
					state.put("selected", mc.player.getInventory().getSelectedSlot());
					state.put("stack_changed", held != lastHeld);
					lastHeld = held;
				}
				trace.add(state);
				tick++;
				packets = new ArrayList<>();
				capturing = tick < scenario.totalTicks();
				if (tick >= scenario.totalTicks()) {
					releaseKeys(mc);
					if (mc.screen != null) {
						mc.player.closeContainer();
					}
					removeTargets(mc);
					removeMount(mc);
					serverMobs.clear();
					write();
					next(mc);
				}
				break;
			default:
				break;
		}
	}

	private static String stateId(BlockState state) {
		StringBuilder out = new StringBuilder(blockId(state.getBlock()));
		List<String> props = new ArrayList<>();
		for (Map.Entry<Property<?>, Comparable<?>> entry : state.getValues().entrySet()) {
			props.add(entry.getKey().getName() + "=" + valueName(entry.getKey(), entry.getValue()));
		}
		if (!props.isEmpty()) {
			out.append('[');
			out.append(String.join(",", props));
			out.append(']');
		}
		return out.toString();
	}

	private static String packetWire(Packet<?> packet) {
		RegistryAccess registries = Minecraft.getInstance().level.registryAccess();
		try {
			Field field = packet.getClass().getDeclaredField("STREAM_CODEC");
			field.setAccessible(true);
			Object codec = field.get(null);
			RegistryFriendlyByteBuf buf = new RegistryFriendlyByteBuf(Unpooled.buffer(), registries);
			encode(codec, buf, packet);
			return hex(buf);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot serialize " + packet.getClass().getName(), e);
		}
	}

	@SuppressWarnings("unchecked")
	private static ClientboundSetEntityMotionPacket roundTrip(ClientboundSetEntityMotionPacket packet) {
		RegistryAccess registries = Minecraft.getInstance().level.registryAccess();
		try {
			Field field = packet.getClass().getDeclaredField("STREAM_CODEC");
			field.setAccessible(true);
			StreamCodec<FriendlyByteBuf, ClientboundSetEntityMotionPacket> codec =
					(StreamCodec<FriendlyByteBuf, ClientboundSetEntityMotionPacket>) field.get(null);
			RegistryFriendlyByteBuf buf = new RegistryFriendlyByteBuf(Unpooled.buffer(), registries);
			codec.encode(buf, packet);
			return codec.decode(buf);
		} catch (ReflectiveOperationException e) {
			throw new IllegalStateException("cannot round-trip " + packet.getClass().getName(), e);
		}
	}

	@SuppressWarnings("unchecked")
	private static void encode(Object codec, FriendlyByteBuf buf, Packet<?> packet) {
		((StreamCodec<FriendlyByteBuf, Packet<?>>) codec).encode(buf, packet);
	}

	private static String hex(FriendlyByteBuf buf) {
		byte[] bytes = new byte[buf.readableBytes()];
		buf.getBytes(buf.readerIndex(), bytes);
		StringBuilder hex = new StringBuilder();
		for (byte b : bytes) {
			hex.append(String.format("%02x", b));
		}
		return hex.toString();
	}

	private void boot(Minecraft mc) {
		if (mc.level != null || mc.screen == null) {
			return;
		}
		Options options = mc.options;
		options.pauseOnLostFocus = false;
		options.getSoundSourceOptionInstance(SoundSource.MASTER).set(0.0);
		File saves = new File(mc.gameDirectory, "saves/" + WORLD);
		deleteTree(saves);
		LevelSettings info = new LevelSettings(WORLD, GameType.SURVIVAL, false, Difficulty.NORMAL, true,
				new GameRules(FeatureFlags.VANILLA_SET), WorldDataConfiguration.DEFAULT);
		mc.createWorldOpenFlows().createFreshLevel(WORLD, info, new WorldOptions(0L, false, false), provider -> {
			HolderLookup.RegistryLookup<FlatLevelGeneratorPreset> presets =
					provider.lookupOrThrow(Registries.FLAT_LEVEL_GENERATOR_PRESET);
			FlatLevelGeneratorSettings settings =
					presets.getOrThrow(FlatLevelGeneratorPresets.THE_VOID).value().settings();
			HolderLookup.RegistryLookup<net.minecraft.world.level.dimension.DimensionType> types =
					provider.lookupOrThrow(Registries.DIMENSION_TYPE);
			Holder<net.minecraft.world.level.dimension.DimensionType> overworld =
					types.getOrThrow(BuiltinDimensionTypes.OVERWORLD);
			Map<ResourceKey<LevelStem>, LevelStem> stems = new HashMap<>();
			stems.put(LevelStem.OVERWORLD, new LevelStem(overworld, new FlatLevelSource(settings)));
			return new WorldDimensions(stems);
		}, mc.screen);
		phase = Phase.WAIT_WORLD;
		log("creating oracle world");
	}

	private void next(Minecraft mc) {
		previous = scenario;
		index++;
		if (index >= scenarioFiles.size()) {
			phase = Phase.DONE;
			log("all scenarios recorded");
			mc.stop();
			return;
		}
		File file = scenarioFiles.get(index);
		try (Reader reader = Files.newBufferedReader(file.toPath(), StandardCharsets.UTF_8)) {
			scenario = gson.fromJson(reader, Scenario.class);
		} catch (IOException e) {
			throw new IllegalStateException("cannot read " + file, e);
		}
		scenario.validate(file.getName());
		log("scenario " + scenario.name);
		phase = Phase.SETUP;
	}

	private void setup(Minecraft mc) {
		IntegratedServer server = mc.getSingleplayerServer();
		Scenario clear = previous;
		Scenario target = scenario;
		phase = Phase.WAIT_SETUP;
		waited = 0;
		MultiPlayerGameModeAccessor digging = (MultiPlayerGameModeAccessor) mc.gameMode;
		digging.makoSetBreaking(false);
		digging.makoSetCooldown(0);
		digging.makoSetProgress(0.0F);
		digging.makoSetBreakingPos(null);
		mc.player.getInventory().setSelectedSlot(target.selected);
		if (mc.screen != null) {
			mc.player.closeContainer();
		}
		for (MobEffectInstance effect : new ArrayList<>(mc.player.getActiveEffects())) {
			mc.player.removeEffect(effect.getEffect());
		}
		if (target.fall) {
			mc.player.fallDistance = 0.0F;
		}
		server.execute(() -> {
			ServerLevel world = server.overworld();
			if (clear != null) {
				for (Scenario.Box box : clear.blocks) {
					fill(world, box, Blocks.AIR.defaultBlockState());
				}
				if (clear.probe.length > 0) {
					Scenario.Box area = new Scenario.Box();
					area.from = new int[] {-4, 4, -3};
					area.to = new int[] {4, 12, 8};
					fill(world, area, Blocks.AIR.defaultBlockState());
				}
			}
			for (Scenario.Box box : target.blocks) {
				fill(world, box, parseState(box.state));
			}
			ServerPlayer player = server.getPlayerList().getPlayers().get(0);
			if (player.getVehicle() != null) {
				player.stopRiding();
			}
			player.getFoodData().setFoodLevel(target.food);
			player.setHealth(20.0F);
			if (target.fall) {
				player.fallDistance = 0.0F;
			}
			player.clearFire();
			player.removeAllEffects();
			for (Object[] added : modifiersAdded) {
				AttributeInstance instance = player.getAttribute((Holder<Attribute>) added[0]);
				instance.removeModifier((Identifier) added[1]);
			}
			modifiersAdded.clear();
			player.addEffect(new MobEffectInstance(BuiltInRegistries.MOB_EFFECT
					.getOrThrow(ResourceKey.create(Registries.MOB_EFFECT, Identifier.parse("minecraft:fire_resistance"))),
					1000000, 0, false, false));
			for (Scenario.Effect effect : target.effects) {
				player.addEffect(new MobEffectInstance(effectHolder(effect.effect), effect.duration,
						effect.amplifier, false, false));
			}
			if (player.containerMenu != player.inventoryMenu) {
				player.closeContainer();
			}
			player.getInventory().clearContent();
			player.setItemSlot(EquipmentSlot.HEAD, ItemStack.EMPTY);
			player.setItemSlot(EquipmentSlot.CHEST, ItemStack.EMPTY);
			player.setItemSlot(EquipmentSlot.LEGS, ItemStack.EMPTY);
			player.setItemSlot(EquipmentSlot.FEET, ItemStack.EMPTY);
			player.setItemSlot(EquipmentSlot.OFFHAND, ItemStack.EMPTY);
			if (target.offhand != null) {
				player.setItemSlot(EquipmentSlot.OFFHAND, stack(target.offhand));
			}
			for (Scenario.Stack stack : target.inventory) {
				player.getInventory().setItem(stack.slot + 9, stack(stack));
			}
			for (Scenario.Stack stack : target.hotbar) {
				player.getInventory().setItem(stack.slot, stack(stack));
			}
			for (Scenario.Stack stack : target.armor) {
				player.setItemSlot(ARMOR_SLOTS[stack.slot], stack(stack));
			}
			if (target.elytra) {
				player.setItemSlot(EquipmentSlot.CHEST, new ItemStack(item("minecraft:elytra"), 1));
			}
			if (target.riptide) {
				ItemStack trident = new ItemStack(item("minecraft:trident"), 1);
				Holder<Enchantment> riptide = player.level().registryAccess()
						.lookupOrThrow(Registries.ENCHANTMENT)
						.getOrThrow(ResourceKey.create(Registries.ENCHANTMENT,
								Identifier.parse("minecraft:riptide")));
				trident.enchant(riptide, 1);
				player.getInventory().setItem(target.selected, trident);
			}
			GameType mode = target.adventure ? GameType.ADVENTURE
					: target.spectator ? GameType.SPECTATOR
					: target.creative ? GameType.CREATIVE : GameType.SURVIVAL;
			if (mode != modeNow || abilitiesTouched) {
				player.setGameMode(mode);
				player.getAbilities().setFlyingSpeed(0.05F);
				player.getAbilities().setWalkingSpeed(0.1F);
				player.onUpdateAbilities();
				modeNow = mode;
				abilitiesTouched = false;
			}
			player.connection.teleport(target.start.x, target.start.y, target.start.z,
					target.start.yaw, target.start.pitch);
		});
	}

	private static final EquipmentSlot[] ARMOR_SLOTS = {
			EquipmentSlot.FEET, EquipmentSlot.LEGS, EquipmentSlot.CHEST, EquipmentSlot.HEAD};

	private void runEvents(Minecraft mc) {
		for (Scenario.Event event : scenario.events) {
			if (event.tick != tick) {
				continue;
			}
			IntegratedServer server = mc.getSingleplayerServer();
			if (event.velocity != null) {
				double[] v = event.velocity;
				mc.player.setDeltaMovement(v[0], v[1], v[2]);
			}
			if (event.serverMotion != null) {
				double[] v = event.serverMotion;
				ClientboundSetEntityMotionPacket packet =
						new ClientboundSetEntityMotionPacket(mc.player.getId(), new Vec3(v[0], v[1], v[2]));
				roundTrip(packet).handle(mc.getConnection());
			}
			if (event.serverMob != null) {
				Scenario.Target t = event.serverMob;
				server.execute(() -> {
					ServerLevel level = server.overworld();
					EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(t.name));
					Entity entity = type.create(level, EntitySpawnReason.COMMAND);
					if (entity == null) {
						throw new IllegalStateException("cannot create server mob " + t.name);
					}
					entity.setPos(t.x, t.y, t.z);
					entity.setYRot(0.0F);
					entity.setXRot(0.0F);
					entity.setSilent(true);
					if (entity instanceof Mob mob) {
						mob.setNoAi(true);
						if (t.item != null) {
							mob.setItemSlot(EquipmentSlot.MAINHAND, new ItemStack(item(t.item), 1));
						}
					}
					level.addFreshEntity(entity);
					serverMobs.add(entity);
				});
			}
			if (Boolean.TRUE.equals(event.serverMobAttack)) {
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					for (Entity entity : serverMobs) {
						if (entity instanceof Mob mob) {
							mob.doHurtTarget(server.overworld(), player);
						}
					}
				});
			}
			if (event.heldSlot != null) {
				int slot = event.heldSlot;
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					player.getInventory().setSelectedSlot(slot);
					player.connection.send(new ClientboundSetHeldSlotPacket(slot));
				});
			}
			if (event.effect != null) {
				Scenario.Effect effect = event.effect;
				server.execute(() -> serverPlayer(mc).addEffect(new MobEffectInstance(
						effectHolder(effect.effect), effect.duration, effect.amplifier, false, false)));
			}
			if (event.removeEffect != null) {
				String name = event.removeEffect;
				server.execute(() -> serverPlayer(mc).removeEffect(effectHolder(name)));
			}
			if (event.abilities != null) {
				Scenario.Abilities spec = event.abilities;
				abilitiesTouched = true;
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					Abilities abilities = player.getAbilities();
					if (spec.allow != null) {
						abilities.mayfly = spec.allow;
					}
					if (spec.flying != null) {
						abilities.flying = spec.flying;
					}
					if (spec.flySpeed != null) {
						abilities.setFlyingSpeed(spec.flySpeed);
					}
					if (spec.walkSpeed != null) {
						abilities.setWalkingSpeed(spec.walkSpeed);
					}
					if (spec.invulnerable != null) {
						abilities.invulnerable = spec.invulnerable;
					}
					player.onUpdateAbilities();
				});
			}
			if (event.attribute != null) {
				Scenario.Attribute spec = event.attribute;
				Holder<Attribute> attribute = "health".equals(spec.name)
						? Attributes.MAX_HEALTH : Attributes.MOVEMENT_SPEED;
				AttributeModifier modifier = new AttributeModifier(Identifier.fromNamespaceAndPath("mako",
						"oracle-" + spec.uuid), spec.amount, operation(spec.operation));
				server.execute(() -> {
					AttributeInstance instance = serverPlayer(mc).getAttribute(attribute);
					if (spec.remove) {
						instance.removeModifier(modifier.id());
					} else {
						instance.addTransientModifier(modifier);
						modifiersAdded.add(new Object[] {attribute, modifier.id()});
					}
				});
			}
			if (Boolean.TRUE.equals(event.mount)) {
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					Entity boat = EntityType.OAK_BOAT.create(player.level(), EntitySpawnReason.COMMAND);
					boat.setPos(player.getX(), player.getY() - 0.2, player.getZ());
					player.level().addFreshEntity(boat);
					player.startRiding(boat);
				});
			}
			if (event.gamemode != null) {
				GameType mode = GameType.byName(event.gamemode);
				abilitiesTouched = true;
				modeNow = mode;
				server.execute(() -> {
					ServerPlayer player = serverPlayer(mc);
					player.setGameMode(mode);
					player.onUpdateAbilities();
				});
			}
		}
	}

	private static AttributeModifier.Operation operation(String name) {
		return switch (name) {
			case "add_value", "addition" -> AttributeModifier.Operation.ADD_VALUE;
			case "multiply_value", "add_multiplied_base" -> AttributeModifier.Operation.ADD_MULTIPLIED_BASE;
			case "add_multiplied_total", "multiply_total" -> AttributeModifier.Operation.ADD_MULTIPLIED_TOTAL;
			default -> throw new IllegalStateException("unknown attribute operation " + name);
		};
	}

	private static Holder<MobEffect> effectHolder(String name) {
		return BuiltInRegistries.MOB_EFFECT.getOrThrow(ResourceKey.create(Registries.MOB_EFFECT,
				Identifier.parse(name)));
	}

	private static ItemStack stack(Scenario.Stack spec) {
		ItemStack stack = new ItemStack(item(spec.item), spec.count);
		for (Scenario.Ench ench : spec.ench) {
			Holder<Enchantment> holder = Minecraft.getInstance().level.registryAccess()
					.lookupOrThrow(Registries.ENCHANTMENT)
					.getOrThrow(ResourceKey.create(Registries.ENCHANTMENT, Identifier.parse(ench.id)));
			stack.enchant(holder, ench.level);
		}
		return stack;
	}

	private static Item item(String name) {
		return BuiltInRegistries.ITEM.getValue(Identifier.parse(name));
	}

	private void clearServerEntities(Minecraft mc) {
		IntegratedServer server = mc.getSingleplayerServer();
		server.execute(() -> {
			List<Entity> snapshot = new ArrayList<>();
			for (Entity entity : entities(server.overworld())) {
				snapshot.add(entity);
			}
			for (Entity entity : snapshot) {
				if (!(entity instanceof net.minecraft.world.entity.player.Player)) {
					entity.remove(Entity.RemovalReason.DISCARDED);
				}
			}
		});
	}

	private static Iterable<Entity> entities(ServerLevel world) {
		return world.getAllEntities();
	}

	private boolean stuck(String why) {
		if (waited == MAX_WAIT_TICKS) {
			log("setup is waiting for the client: " + why);
		}
		return false;
	}

	private boolean setupVisible(Minecraft mc) {
		LocalPlayer player = mc.player;
		if (removeStrayClientEntities(mc)) {
			return stuck("a stray entity");
		}
		if (Math.abs(player.getX() - scenario.start.x) > 1.0E-9
				|| Math.abs(player.getZ() - scenario.start.z) > 1.0E-9) {
			return stuck("the player is at " + player.getX() + "," + player.getZ());
		}
		for (Scenario.Stack stack : scenario.hotbar) {
			ItemStack seen = mc.player.getInventory().getItem(stack.slot);
			if (seen.isEmpty() || !itemId(seen.getItem()).equals(itemId(item(stack.item)))
					|| seen.getCount() != stack.count) {
				return stuck("hotbar slot " + stack.slot + " holds " + seen);
			}
		}
		if (!handMatches(mc)) {
			return stuck("the held item does not match");
		}
		for (Scenario.Stack stack : scenario.inventory) {
			ItemStack seen = mc.player.getInventory().getItem(stack.slot + 9);
			if (seen.isEmpty() || !itemId(seen.getItem()).equals(itemId(item(stack.item)))
					|| seen.getCount() != stack.count) {
				return false;
			}
		}
		if (scenario.offhand != null) {
			ItemStack seen = mc.player.getItemBySlot(EquipmentSlot.OFFHAND);
			if (seen.isEmpty() || !itemId(seen.getItem()).equals(itemId(item(scenario.offhand.item)))) {
				return stuck("the off hand holds " + seen);
			}
		}
		for (Scenario.Stack stack : scenario.armor) {
			ItemStack seen = mc.player.getItemBySlot(ARMOR_SLOTS[stack.slot]);
			if (seen.isEmpty() || !itemId(seen.getItem()).equals(itemId(item(stack.item)))) {
				return false;
			}
		}
		for (Scenario.Effect effect : scenario.effects) {
			if (!mc.player.hasEffect(effectHolder(effect.effect))) {
				return false;
			}
		}
		for (Scenario.Box box : scenario.blocks) {
			if (scenario.loose) {
				continue;
			}
			BlockState wanted = parseState(box.state);
			if (!mc.level.getBlockState(new BlockPos(box.from[0], box.from[1], box.from[2])).equals(wanted)
					|| !mc.level.getBlockState(new BlockPos(box.to[0], box.to[1], box.to[2])).equals(wanted)) {
				if (waited == MAX_WAIT_TICKS) {
					log("setup block " + box.state + " at " + Arrays.toString(box.from) + " is "
							+ stateId(mc.level.getBlockState(new BlockPos(box.from[0], box.from[1], box.from[2]))));
				}
				return false;
			}
		}
		return true;
	}

	private boolean handMatches(Minecraft mc) {
		ItemStack held = mc.player.getInventory().getSelectedItem();
		for (Scenario.Stack stack : scenario.hotbar) {
			if (stack.slot == mc.player.getInventory().getSelectedSlot()) {
				return !held.isEmpty() && itemId(held.getItem()).equals(itemId(item(stack.item)));
			}
		}
		return held.isEmpty();
	}

	private static void fill(ServerLevel world, Scenario.Box box, BlockState state) {
		for (int x = Math.min(box.from[0], box.to[0]); x <= Math.max(box.from[0], box.to[0]); x++) {
			for (int y = Math.min(box.from[1], box.to[1]); y <= Math.max(box.from[1], box.to[1]); y++) {
				for (int z = Math.min(box.from[2], box.to[2]); z <= Math.max(box.from[2], box.to[2]); z++) {
					world.setBlock(new BlockPos(x, y, z), state, Block.UPDATE_ALL);
				}
			}
		}
	}

	private static BlockState parseState(String text) {
		int open = text.indexOf('[');
		String name = open < 0 ? text : text.substring(0, open);
		Block block = BuiltInRegistries.BLOCK.getValue(Identifier.parse(name));
		if (block == null) {
			throw new IllegalStateException("unknown block " + name);
		}
		BlockState state = block.defaultBlockState();
		if (open >= 0) {
			if (!text.endsWith("]")) {
				throw new IllegalStateException("bad block state " + text);
			}
			for (String pair : text.substring(open + 1, text.length() - 1).split(",")) {
				String[] kv = pair.split("=", 2);
				if (kv.length != 2) {
					throw new IllegalStateException("bad property " + pair + " in " + text);
				}
				Property<?> property = block.getStateDefinition().getProperty(kv[0]);
				if (property == null) {
					throw new IllegalStateException("no property " + kv[0] + " on " + name);
				}
				state = applyProperty(state, property, kv[1]);
			}
		}
		return state;
	}

	@SuppressWarnings("unchecked")
	private static <T extends Comparable<T>> BlockState applyProperty(BlockState state, Property<T> property,
			String text) {
		T value = property.getValue(text).orElse(null);
		if (value == null) {
			throw new IllegalStateException("bad value " + text + " for " + property.getName());
		}
		return state.setValue(property, value);
	}

	private static String valueName(Property<?> property, Comparable<?> value) {
		return propertyName(property, value);
	}

	@SuppressWarnings("unchecked")
	private static <T extends Comparable<T>> String propertyName(Property<T> property, Comparable<?> value) {
		return property.getName((T) value);
	}

	private void applyInput(Minecraft mc, Input input) {
		current = input;
		Options o = mc.options;
		o.keyUp.setDown(input.forward);
		o.keyDown.setDown(input.back);
		o.keyLeft.setDown(input.left);
		o.keyRight.setDown(input.right);
		o.keyJump.setDown(input.jump);
		o.keyShift.setDown(input.sneak);
		o.keySprint.setDown(input.sprint);
		o.keyAttack.setDown(input.attackHeld);
		o.keyUse.setDown(input.useHeld);
		if (input.useClick) {
			KeyMapping.click(o.keyUse.getDefaultKey());
		}
		if (input.slot != null) {
			mc.player.getInventory().setSelectedSlot(input.slot);
		}
		if (input.click) {
			KeyMapping.click(o.keyAttack.getDefaultKey());
		}
		if (input.pick) {
			KeyMapping.click(o.keyPickItem.getDefaultKey());
		}
		if (input.yaw != null) {
			yaw = input.yaw;
		}
		if (input.pitch != null) {
			pitch = input.pitch;
		}
		pinRotation(mc);
		if (input.velocity != null) {
			mc.player.setDeltaMovement(input.velocity[0], input.velocity[1], input.velocity[2]);
		}
	}

	private void spawnTargets(Minecraft mc) {
		for (int i = 0; i < scenario.entities.size(); i++) {
			Scenario.Target t = scenario.entities.get(i);
			Entity entity;
			if ("mob".equals(t.type)) {
				EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(t.name));
				entity = type.create(mc.level, EntitySpawnReason.COMMAND);
			} else if ("object".equals(t.type)) {
				EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(t.name));
				entity = type.create(mc.level, EntitySpawnReason.COMMAND);
			} else {
				entity = new RemotePlayer(mc.level, new GameProfile(new UUID(0L, i + 1L), "target" + i));
			}
			if (entity == null) {
				throw new IllegalStateException("cannot create entity " + t.type + " " + t.name);
			}
			entity.setPos(t.x, t.y, t.z);
			entity.setYRot(0.0F);
			entity.setXRot(0.0F);
			entity.setId(FIRST_ENTITY_ID + i);
			mc.level.addEntity(entity);
			targets.add(entity);
		}
	}

	private void spawnMount(Minecraft mc) {
		Scenario.Mount m = scenario.mount;
		if (m == null) {
			return;
		}
		EntityType<?> type = BuiltInRegistries.ENTITY_TYPE.getValue(Identifier.parse(m.name));
		Entity entity = type.create(mc.level, EntitySpawnReason.COMMAND);
		if (entity == null) {
			throw new IllegalStateException("cannot create mount " + m.name);
		}
		entity.setPos(m.x, m.y, m.z);
		entity.setYRot(m.yaw);
		entity.setXRot(0.0F);
		entity.setId(FIRST_ENTITY_ID + 50);
		mc.level.addEntity(entity);
		mc.player.startRiding(entity);
		mounted = entity;
	}

	private void removeMount(Minecraft mc) {
		if (mounted != null) {
			mc.player.stopRiding();
			mc.level.removeEntity(mounted.getId(), Entity.RemovalReason.DISCARDED);
			mounted = null;
		}
	}

	private static Map<String, Object> vehicleState(Entity e) {
		Map<String, Object> v = new LinkedHashMap<>();
		Vec3 motion = e.getDeltaMovement();
		v.put("x", bits(e.getX()));
		v.put("y", bits(e.getY()));
		v.put("z", bits(e.getZ()));
		v.put("motion_x", bits(motion.x));
		v.put("motion_y", bits(motion.y));
		v.put("motion_z", bits(motion.z));
		v.put("yaw", Integer.toHexString(Float.floatToRawIntBits(e.getYRot())));
		v.put("pitch", Integer.toHexString(Float.floatToRawIntBits(e.getXRot())));
		v.put("on_ground", e.onGround());
		return v;
	}

	private boolean removeStrayClientEntities(Minecraft mc) {
		boolean removed = false;
		for (Entity entity : mc.level.entitiesForRendering()) {
			if (!(entity instanceof net.minecraft.world.entity.player.Player) && !targets.contains(entity)
					&& entity != mounted) {
				mc.level.removeEntity(entity.getId(), Entity.RemovalReason.DISCARDED);
				removed = true;
			}
		}
		return removed;
	}

	private void removeTargets(Minecraft mc) {
		for (Entity entity : targets) {
			mc.level.removeEntity(entity.getId(), Entity.RemovalReason.DISCARDED);
		}
		targets.clear();
	}

	private void pinRotation(Minecraft mc) {
		mc.player.setYRot(yaw);
		mc.player.setXRot(pitch);
		mc.player.yRotO = yaw;
		mc.player.xRotO = pitch;
	}

	private void releaseKeys(Minecraft mc) {
		if (current != null) {
			KeyMapping.releaseAll();
			current = null;
		}
	}

	public void sent(Packet<?> packet) {
		if (!capturing) {
			return;
		}
		Map<String, Object> p = new LinkedHashMap<>();
		if (packet instanceof ServerboundMovePlayerPacket) {
			ServerboundMovePlayerPacket move = (ServerboundMovePlayerPacket) packet;
			boolean position = move.hasPosition();
			boolean look = move.hasRotation();
			p.put("type", position && look ? "position_look" : position ? "position" : look ? "look" : "ground");
			if (position) {
				p.put("x", bits(move.getX(0.0)));
				p.put("y", bits(move.getY(0.0)));
				p.put("z", bits(move.getZ(0.0)));
			}
			if (look) {
				p.put("yaw", Integer.toHexString(Float.floatToRawIntBits(move.getYRot(0.0F))));
				p.put("pitch", Integer.toHexString(Float.floatToRawIntBits(move.getXRot(0.0F))));
			}
			p.put("on_ground", move.isOnGround());
			p.put("horizontal_collision", move.horizontalCollision());
		} else if (packet instanceof ServerboundPlayerInputPacket) {
			p.put("type", "input");
			p.put("bits", inputBits(((ServerboundPlayerInputPacket) packet).input()));
		} else if (packet instanceof ServerboundPlayerCommandPacket) {
			p.put("type", "action");
			ServerboundPlayerCommandPacket command = (ServerboundPlayerCommandPacket) packet;
			p.put("action", command.getAction().name());
			if (command.getAction() == ServerboundPlayerCommandPacket.Action.START_RIDING_JUMP) {
				p.put("jump", command.getData());
			}
		} else if (packet instanceof ServerboundPlayerActionPacket) {
			ServerboundPlayerActionPacket action = (ServerboundPlayerActionPacket) packet;
			p.put("type", "dig");
			p.put("action", action.getAction().name());
			BlockPos pos = action.getPos();
			p.put("pos", Arrays.asList(pos.getX(), pos.getY(), pos.getZ()));
			p.put("face", action.getDirection().get3DDataValue());
			p.put("sequence", action.getSequence());
		} else if (packet instanceof ServerboundUseItemOnPacket) {
			ServerboundUseItemOnPacket use = (ServerboundUseItemOnPacket) packet;
			p.put("type", "use_item");
			BlockPos at = use.getHitResult().getBlockPos();
			p.put("pos", Arrays.asList(at.getX(), at.getY(), at.getZ()));
			p.put("face", use.getHitResult().getDirection().get3DDataValue());
			if (scenario.wire) {
				p.put("wire", packetWire(use));
			}
		} else if (packet instanceof ServerboundUseItemPacket) {
			p.put("type", "use");
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundInteractPacket) {
			p.put("type", "use_entity");
			p.put("sneak", ((ServerboundInteractPacket) packet).isUsingSecondaryAction());
			if (scenario.combat) {
				p.put("wire", packetWire(packet));
			}
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundContainerClickPacket) {
			p.put("type", "click_window");
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundContainerClosePacket) {
			p.put("type", "close_window");
			p.put("window", ((ServerboundContainerClosePacket) packet).getContainerId());
		} else if (packet instanceof ServerboundSetCreativeModeSlotPacket) {
			p.put("type", "creative_action");
			p.put("slot", (int) ((ServerboundSetCreativeModeSlotPacket) packet).slotNum());
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundClientCommandPacket) {
			p.put("type", "client_status");
			p.put("mode", ((ServerboundClientCommandPacket) packet).getAction().name());
		} else if (packet instanceof ServerboundSetCarriedItemPacket) {
			p.put("type", "held_item");
			p.put("slot", ((ServerboundSetCarriedItemPacket) packet).getSlot());
		} else if (packet instanceof ServerboundPlayerAbilitiesPacket) {
			p.put("type", "abilities");
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundMoveVehiclePacket) {
			p.put("type", "steer");
			if (scenario.wire) {
				p.put("wire", packetWire(packet));
			}
		} else if (packet instanceof ServerboundSwingPacket) {
			p.put("type", "swing");
			p.put("hand", ((ServerboundSwingPacket) packet).getHand().name());
		} else if (scenario.combat && packet.getClass().getName().contains(".Serverbound")) {
			p.put("type", "other");
			p.put("class", packet.getClass().getSimpleName());
		} else {
			return;
		}
		packets.add(p);
	}

	private Vec3 motionBefore;

	public void beforeMotion() {
		Minecraft mc = Minecraft.getInstance();
		if (capturing && mc.isSameThread() && mc.player != null) {
			motionBefore = mc.player.getDeltaMovement();
		}
	}

	public void afterMotion() {
		Minecraft mc = Minecraft.getInstance();
		if (motionBefore != null && mc.isSameThread() && mc.player != null) {
			Vec3 now = mc.player.getDeltaMovement();
			if (!now.equals(motionBefore)) {
				motionAfterPacket = now;
			}
			motionBefore = null;
		}
	}

	private void combatState(Minecraft mc, Map<String, Object> state) {
		LocalPlayer p = mc.player;
		state.put("attack_speed", bits(p.getAttributeValue(Attributes.ATTACK_SPEED)));
		state.put("using", p.isUsingItem());
		state.put("use_ticks", p.getTicksUsingItem());
		state.put("blocking", p.isBlocking());
		state.put("cooldown", p.getCooldowns().isOnCooldown(p.getMainHandItem())
				|| p.getCooldowns().isOnCooldown(p.getOffhandItem()));
		state.put("health", Integer.toHexString(Float.floatToRawIntBits(p.getHealth())));
		if (p.isUsingItem()) {
			state.put("use_hand", p.getUsedItemHand().name());
		}
		Entity picked = mc.crosshairPickEntity;
		if (picked != null) {
			state.put("crosshair_entity", picked.getId());
		}
		if (motionAfterPacket != null) {
			state.put("motion_after_packet", Arrays.asList(bits(motionAfterPacket.x), bits(motionAfterPacket.y),
					bits(motionAfterPacket.z)));
			motionAfterPacket = null;
		}
		if (!serverMobs.isEmpty()) {
			List<Map<String, Object>> mobs = new ArrayList<>();
			for (Entity entity : serverMobs) {
				Map<String, Object> m = new LinkedHashMap<>();
				m.put("id", entity.getId());
				if (entity instanceof LivingEntity living) {
					m.put("health", Integer.toHexString(Float.floatToRawIntBits(living.getHealth())));
				}
				m.put("on_client", mc.level.getEntity(entity.getId()) != null);
				mobs.add(m);
			}
			state.put("server_mobs", mobs);
		}
	}

	private static int inputBits(net.minecraft.world.entity.player.Input input) {
		if (input == null) {
			return 0;
		}
		int bits = 0;
		if (input.forward()) bits |= 1;
		if (input.backward()) bits |= 2;
		if (input.left()) bits |= 4;
		if (input.right()) bits |= 8;
		if (input.jump()) bits |= 16;
		if (input.shift()) bits |= 32;
		if (input.sprint()) bits |= 64;
		return bits;
	}

	private static List<Map<String, Object>> effectsState(LocalPlayer p) {
		List<Map<String, Object>> out = new ArrayList<>();
		for (MobEffectInstance effect : p.getActiveEffects()) {
			Map<String, Object> e = new LinkedHashMap<>();
			e.put("id", BuiltInRegistries.MOB_EFFECT.getKey(effect.getEffect().value()).toString());
			e.put("amplifier", effect.getAmplifier());
			e.put("duration", effect.getDuration());
			out.add(e);
		}
		return out;
	}

	private static Map<String, Object> attributesState(LocalPlayer p, boolean sprint) {
		Map<String, Object> out = new LinkedHashMap<>();
		Holder<Attribute>[] watched = new Holder[] {Attributes.MOVEMENT_SPEED, Attributes.MAX_HEALTH};
		for (Holder<Attribute> attribute : watched) {
			AttributeInstance instance = p.getAttribute(attribute);
			Map<String, Object> a = new LinkedHashMap<>();
			a.put("base", bits(instance.getBaseValue()));
			a.put("value", bits(instance.getValue()));
			List<Map<String, Object>> modifiers = new ArrayList<>();
			for (AttributeModifier modifier : instance.getModifiers()) {
				Map<String, Object> m = new LinkedHashMap<>();
				m.put("id", modifier.id().toString());
				m.put("amount", bits(modifier.amount()));
				m.put("operation", modifier.operation().toString());
				modifiers.add(m);
			}
			a.put("modifiers", modifiers);
			out.put(attribute == Attributes.MAX_HEALTH ? "max_health" : "movement_speed", a);
		}
		out.put("max_health_float", Integer.toHexString(Float.floatToRawIntBits(p.getMaxHealth())));
		return out;
	}

	private static Map<String, Object> abilitiesState(LocalPlayer p) {
		Abilities abilities = p.getAbilities();
		Map<String, Object> a = new LinkedHashMap<>();
		a.put("flying", abilities.flying);
		a.put("allow_flying", abilities.mayfly);
		a.put("invulnerable", abilities.invulnerable);
		a.put("creative_mode", abilities.instabuild);
		a.put("fly_speed", Integer.toHexString(Float.floatToRawIntBits(abilities.getFlyingSpeed())));
		a.put("walk_speed", Integer.toHexString(Float.floatToRawIntBits(abilities.getWalkingSpeed())));
		return a;
	}

	private Map<String, Object> snapshot(LocalPlayer p, int tick) {
		Map<String, Object> s = new LinkedHashMap<>();
		Vec3 motion = p.getDeltaMovement();
		s.put("tick", tick);
		s.put("x", bits(p.getX()));
		s.put("y", bits(p.getY()));
		s.put("z", bits(p.getZ()));
		s.put("motion_x", bits(motion.x));
		s.put("motion_y", bits(motion.y));
		s.put("motion_z", bits(motion.z));
		s.put("yaw", Integer.toHexString(Float.floatToRawIntBits(p.getYRot())));
		s.put("pitch", Integer.toHexString(Float.floatToRawIntBits(p.getXRot())));
		s.put("on_ground", p.onGround());
		s.put("sprinting", p.isSprinting());
		s.put("sneaking", p.isShiftKeyDown());
		s.put("collided_horizontally", p.horizontalCollision);
		Pose pose = p.getPose();
		s.put("pose", pose.name());
		s.put("eye_height", Integer.toHexString(Float.floatToRawIntBits(p.getEyeHeight())));
		s.put("bb_width", Integer.toHexString(Float.floatToRawIntBits(p.getBbWidth())));
		s.put("bb_height", Integer.toHexString(Float.floatToRawIntBits(p.getBbHeight())));
		s.put("input", inputBits(p.input.keyPresses));
		s.put("attack_progress", Integer.toHexString(Float.floatToRawIntBits(p.getAttackStrengthScale(0.5F))));
		if (scenario.particles) {
			s.put("particles", String.valueOf(Minecraft.getInstance().particleEngine.countParticles()));
		}
		if (scenario.fall) {
			s.put("fall_distance", Long.toHexString(Double.doubleToRawLongBits(p.fallDistance)));
			s.put("health", p.getHealth());
		}
		return s;
	}

	private static String bits(double value) {
		return Long.toHexString(Double.doubleToRawLongBits(value));
	}

	private static String itemId(Item item) {
		return BuiltInRegistries.ITEM.getKey(item).toString();
	}

	private static String blockId(Block block) {
		return BuiltInRegistries.BLOCK.getKey(block).toString();
	}

	private void write() {
		Map<String, Object> out = new LinkedHashMap<>();
		out.put("scenario", scenario.name);
		out.put("version", "1.21.11");
		out.put("ticks", trace);
		File file = new File(outDir, scenario.name + ".json");
		try (Writer writer = Files.newBufferedWriter(file.toPath(), StandardCharsets.UTF_8)) {
			gson.toJson(out, writer);
		} catch (IOException e) {
			throw new IllegalStateException("cannot write " + file, e);
		}
		log("wrote " + file);
	}

	private void fail(Minecraft mc, String reason) {
		log("FAILED " + scenario.name + ": " + reason);
		phase = Phase.DONE;
		mc.stop();
	}

	private static ServerPlayer serverPlayer(Minecraft mc) {
		IntegratedServer server = mc.getSingleplayerServer();
		if (server == null || server.getPlayerList().getPlayers().isEmpty()) {
			return null;
		}
		return server.getPlayerList().getPlayers().get(0);
	}

	private static void deleteTree(File file) {
		if (!file.exists()) {
			return;
		}
		File[] children = file.listFiles();
		if (children != null) {
			for (File child : children) {
				deleteTree(child);
			}
		}
		if (!file.delete()) {
			throw new IllegalStateException("cannot delete " + file);
		}
	}

	private static void log(String message) {
		System.out.println("[mako-oracle] " + message);
	}
}
