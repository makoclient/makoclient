package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;

import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import net.minecraft.block.Block;
import net.minecraft.client.MinecraftClient;
import net.minecraft.entity.Entity;
import net.minecraft.entity.EntityType;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.TntEntity;
import net.minecraft.entity.boss.WitherEntity;
import net.minecraft.entity.boss.dragon.EnderDragonEntity;
import net.minecraft.entity.mob.GuardianEntity;
import net.minecraft.entity.mob.SlimeEntity;
import net.minecraft.entity.passive.AnimalEntity;
import net.minecraft.entity.passive.WolfEntity;
import net.minecraft.entity.projectile.AbstractArrowEntity;
import net.minecraft.entity.vehicle.FurnaceMinecartEntity;
import net.minecraft.item.DyeItem;
import net.minecraft.item.Item;
import net.minecraft.util.math.BlockPos;
import net.minecraft.world.explosion.Explosion;

/** The entities of {@link SpawnProbe}, each in a state in which it gives off particles. */
final class SpawnCases {
	private static final int RUNS = 25;
	private static final int STONE = 1;
	private static final int WATER = 9;
	private static final int FLAGS = 16;
	private static final int TARGET = 17;
	private static final int SWIMS = 2;
	private static final int ELDER = 4;

	private final MinecraftClient mc;
	private final SpawnProbe probe;
	private final Random random = new Random(11L);

	SpawnCases(MinecraftClient mc, SpawnProbe probe) {
		this.mc = mc;
		this.probe = probe;
	}

	void run() throws IOException, ReflectiveOperationException {
		mc.world.setRainGradient(0.0F);
		for (int run = 0; run < RUNS; run++) {
			dry();
			wet(run);
			events();
		}
		probe.fill(0);
	}

	private Entity create(String name) throws ReflectiveOperationException {
		Entity entity = EntityType.createInstanceFromName(name, mc.world);
		entity.setEntityId(900_001);
		entity.updatePositionAndAngles(8.0 + random.nextDouble(), 200.0, 8.0 + random.nextDouble(), random.nextFloat() * 360.0F, random.nextFloat() * 60.0F - 30.0F);
		if (entity instanceof LivingEntity) {
			((LivingEntity) entity).bodyYaw = entity.yaw;
			((LivingEntity) entity).setHeadYaw(entity.yaw);
		}
		field(Entity.class, "firstUpdate").setBoolean(entity, false);
		return entity;
	}

	private Entity thrown(String name) throws ReflectiveOperationException {
		Entity entity = create(name);
		push(entity);
		return entity;
	}

	private void push(Entity entity) {
		entity.velocityX = random.nextDouble() - 0.5;
		entity.velocityY = random.nextDouble() * 0.4;
		entity.velocityZ = random.nextDouble() - 0.5;
	}

	private void tick(String name, Entity entity, double... extra) throws IOException, ReflectiveOperationException {
		probe.tick(name, entity, random.nextLong(), extra);
	}

	private void dry() throws IOException, ReflectiveOperationException {
		probe.fill(0);
		tick("enderman", create("Enderman"));
		tick("endermite", create("Endermite"));
		for (int i = 0; i < 6; i++) {
			tick("blaze", create("Blaze"));
		}
		GuardianEntity stranded = (GuardianEntity) create("Guardian");
		stranded.velocityY = 0.3;
		field(GuardianEntity.class, "flopping").setBoolean(stranded, true);
		tick("flop", stranded);
		EnderDragonEntity flier = (EnderDragonEntity) create("EnderDragon");
		flier.prevWingPosition = 0.6F;
		flier.wingPosition = 0.72F;
		tick("wings", flier);
		for (int state = 0; state < 3; state++) {
			WitherEntity wither = (WitherEntity) create("WitherBoss");
			wither.setHealth(state == 1 ? 100.0F : 300.0F);
			wither.setInvulnerabilityTime(state == 2 ? 50 : 0);
			tick("wither", wither, state == 1 ? 1.0 : 0.0, state == 2 ? 1.0 : 0.0);
		}
		for (String name : new String[] {"Slime", "LavaSlime"}) {
			SlimeEntity slime = (SlimeEntity) create(name);
			int size = 1 << random.nextInt(3);
			slime.getDataTracker().setProperty(FLAGS, (byte) size);
			slime.onGround = true;
			tick("slime", slime, size, name.equals("Slime") ? 0.0 : 1.0);
		}
		WolfEntity wolf = (WolfEntity) create("Wolf");
		wolf.handleStatus((byte) 8);
		for (int i = 0; i < 40; i++) {
			tick("wolf", wolf, field(WolfEntity.class, "field_3731").getFloat(wolf) + 0.05F);
		}
		AnimalEntity cow = (AnimalEntity) create("Cow");
		field(AnimalEntity.class, "loveTicks").setInt(cow, 11);
		tick("love", cow);
		for (int huge = 0; huge < 2; huge++) {
			EnderDragonEntity dragon = (EnderDragonEntity) create("EnderDragon");
			dragon.setHealth(0.0F);
			field(EnderDragonEntity.class, "field_3746").setInt(dragon, huge == 0 ? 20 : 185);
			tick("dragon", dragon, huge);
		}
		AbstractArrowEntity arrow = (AbstractArrowEntity) thrown("Arrow");
		arrow.setCritical(true);
		tick("arrow", arrow, 1.0);
		tick("fireball", thrown("SmallFireball"), 0.0);
		tick("eye", thrown("EyeOfEnderSignal"), 0.0);
		TntEntity tnt = (TntEntity) thrown("PrimedTnt");
		field(TntEntity.class, "fuseTimer").setInt(tnt, 40);
		tick("fuse", tnt);
		Entity cart = create("MinecartTNT");
		cart.handleStatus((byte) 10);
		tick("fuse", cart);
		Entity furnace = create("MinecartFurnace");
		field(FurnaceMinecartEntity.class, "fuel").setInt(furnace, 100);
		tick("furnace", furnace);
		Entity boat = create("Boat");
		double way = random.nextDouble() * 6.0;
		double speed = 0.28 + random.nextDouble() * 0.1;
		boat.setVelocityClient(Math.cos(way) * speed, 0.0, Math.sin(way) * speed);
		tick("boat", boat);
		probe.floor(STONE);
		Entity golem = create("VillagerGolem");
		push(golem);
		tick("golem", golem, STONE);
	}

	private void events() throws IOException, ReflectiveOperationException {
		probe.fill(0);
		long seed = random.nextLong();
		probe.event("burst", seed, () -> mc.worldRenderer.processWorldEvent(null, 2004, SpawnProbe.AT, 0));
		probe.worldEvent("dispense", random.nextLong(), 2000, random.nextInt(9));
		probe.worldEvent("eyebreak", random.nextLong(), 2003, 0);
		int potion = 16384 | (random.nextBoolean() ? 5 + random.nextInt(2) * 7 : 1 + random.nextInt(4));
		probe.worldEvent("potion", random.nextLong(), 2002, potion);
		int plant = random.nextBoolean() ? 2 : 59;
		mc.world.setBlockState(SpawnProbe.AT, Block.getById(plant).getDefaultState(), 2);
		int count = random.nextInt(3) * 5;
		((Random) field(Item.class, "RANDOM").get(null)).setSeed(seed);
		probe.event("growth", seed, () -> DyeItem.spawnParticles(mc.world, SpawnProbe.AT, count), count, plant == 2 ? 1.0 : 0.25);
		float power = 1.0F + random.nextInt(4);
		double[] extra = new double[4 + 3 * 5];
		double[] centre = {8.0 + random.nextDouble(), 200.0 + random.nextDouble(), 8.0 + random.nextDouble()};
		extra[0] = power;
		System.arraycopy(centre, 0, extra, 1, 3);
		List<BlockPos> blocks = new ArrayList<>();
		for (int i = 0; i < 5; i++) {
			BlockPos at = SpawnProbe.AT.add(random.nextInt(7) - 3, random.nextInt(5) - 2, random.nextInt(7) - 3);
			blocks.add(at);
			extra[4 + i * 3] = at.getX();
			extra[5 + i * 3] = at.getY();
			extra[6 + i * 3] = at.getZ();
		}
		probe.fill(0);
		probe.event("explosion", seed, () -> new Explosion(mc.world, null, centre[0], centre[1], centre[2], power, blocks).affectWorld(true), extra);
	}

	private void wet(int run) throws IOException, ReflectiveOperationException {
		probe.fill(WATER);
		int elder = run % 2 * ELDER;
		GuardianEntity guardian = (GuardianEntity) create("Guardian");
		guardian.getDataTracker().setProperty(FLAGS, SWIMS | elder);
		field(Entity.class, "touchingWater").setBoolean(guardian, true);
		tick("swim", guardian);
		guardian = (GuardianEntity) create("Guardian");
		guardian.getDataTracker().setProperty(FLAGS, elder);
		field(Entity.class, "touchingWater").setBoolean(guardian, true);
		LivingEntity target = (LivingEntity) create("Cow");
		target.updatePosition(guardian.x + random.nextDouble() * 6.0 - 3.0, 203.0, guardian.z + 4.0);
		guardian.getDataTracker().setProperty(TARGET, 1);
		field(GuardianEntity.class, "cachedBeamTarget").set(guardian, target);
		int ticks = random.nextInt(50);
		field(GuardianEntity.class, "beamTicks").setInt(guardian, ticks);
		tick("beam", guardian, target.x, target.y + target.height * 0.5F, target.z, (ticks + 1) / (float) guardian.getWarmupTime(), guardian.getEyeHeight());
		Entity cow = create("Cow");
		push(cow);
		tick("splash", cow);
		Entity arrow = thrown("Arrow");
		field(Entity.class, "touchingWater").setBoolean(arrow, true);
		tick("arrow", arrow, 0.0);
		for (String[] names : new String[][] {{"Snowball", "thrown"}, {"SmallFireball", "fireball"}, {"EyeOfEnderSignal", "eye"}}) {
			Entity entity = thrown(names[0]);
			field(Entity.class, "touchingWater").setBoolean(entity, true);
			tick(names[1], entity, 1.0);
		}
	}
}
