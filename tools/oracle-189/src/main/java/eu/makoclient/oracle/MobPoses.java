package eu.makoclient.oracle;

import static eu.makoclient.oracle.Reflection.field;

import java.util.LinkedHashMap;
import java.util.Map;
import net.minecraft.entity.LivingEntity;
import net.minecraft.entity.boss.WitherEntity;
import net.minecraft.entity.boss.dragon.EnderDragonEntity;
import net.minecraft.entity.mob.CreeperEntity;
import net.minecraft.entity.mob.GuardianEntity;
import net.minecraft.entity.mob.SlimeEntity;
import net.minecraft.entity.passive.HorseBaseEntity;
import net.minecraft.entity.passive.IronGolemEntity;
import net.minecraft.entity.passive.RabbitEntity;
import net.minecraft.entity.passive.SheepEntity;
import net.minecraft.entity.passive.SquidEntity;
import net.minecraft.entity.passive.WolfEntity;
import net.minecraft.util.math.BlockPos;

/**
 * Poses that the client animates by itself, so that no server sends them. Every value is named after the field of
 * our MobInstance and counted the way our animator does at the end of a tick.
 */
final class MobPoses {
	private static final int SPINE = 24;

	private MobPoses() {
	}

	static Map<String, float[]> apply(LivingEntity entity, String pose) throws ReflectiveOperationException {
		Map<String, float[]> values = new LinkedHashMap<>();
		switch (pose) {
			case "ignites":
				set(entity, CreeperEntity.class, 15, "currentFuseTime", "lastFuseTime");
				break;
			case "shakes":
				set(entity, WolfEntity.class, 0.7F, "field_3731", "field_3732");
				values.put("shake", new float[] {0.35F});
				break;
			case "drips":
				set(entity, WolfEntity.class, true, "field_3729");
				values.put("wet", new float[] {0.0F, eyeLight(entity)});
				break;
			case "dries":
				set(entity, WolfEntity.class, true, "field_3729", "field_3730");
				set(entity, WolfEntity.class, 1.2F, "field_3731", "field_3732");
				values.put("shake", new float[] {0.6F});
				values.put("wet", new float[] {0.6F, eyeLight(entity)});
				break;
			case "lands":
				stretch(entity, -0.4F, values);
				break;
			case "jumps":
				stretch(entity, 0.7F, values);
				break;
			case "dives":
				set(entity, SquidEntity.class, 60.0F, "tiltAngle", "prevTiltAngle");
				set(entity, SquidEntity.class, 200.0F, "rollAngle", "prevRollAngle");
				set(entity, SquidEntity.class, 0.5F, "tentacleAngle", "prevTentacleAngle");
				values.put("lean", new float[] {60.0F, 200.0F});
				break;
			case "swishes":
				set(entity, HorseBaseEntity.class, 3, "field_6897");
				values.put("swish", new float[0]);
				break;
			case "dies1":
			case "dies90":
			case "dies185":
				int ticks = Integer.parseInt(pose.substring(4));
				set(entity, EnderDragonEntity.class, ticks, "field_3746");
				values.put("dying", new float[] {ticks + 1.0F});
				break;
			case "begs":
				set(entity, WolfEntity.class, 1.0F, "field_3727", "field_3728");
				values.put("beg", new float[] {1.0F});
				break;
			case "grazes":
				if (entity instanceof SheepEntity) {
					set(entity, SheepEntity.class, 20, "eatGrassTimer");
					values.put("graze", new float[] {19.0F});
				} else {
					set(entity, HorseBaseEntity.class, 0.6F, "eatingGrassAnimationProgress", "lastEatingGrassAnimationProgress");
					values.put("feed", new float[] {0.6F});
				}
				break;
			case "chews":
				set(entity, HorseBaseEntity.class, 0.8F, "eatingAnimationProgress", "lastEatingAnimationProgress");
				values.put("chew", new float[] {0.8F});
				break;
			case "rears":
				set(entity, HorseBaseEntity.class, 0.7F, "angryAnimationProgress", "lastAngryAnimationProgress");
				values.put("rear", new float[] {0.7F});
				break;
			case "slams":
				set(entity, IronGolemEntity.class, 7, "attackTicksLeft");
				values.put("slam", new float[] {6.0F});
				break;
			case "gives":
				set(entity, IronGolemEntity.class, 100, "lookingAtVillagerTicksLeft");
				values.put("rose", new float[] {99.5F});
				break;
			case "hops":
				set(entity, RabbitEntity.class, 3, "jumpTicks");
				set(entity, RabbitEntity.class, 10, "jumpDuration");
				values.put("hop", new float[] {6.0F});
				break;
			case "sneaks":
				entity.setSneaking(true);
				break;
			case "sprints":
				entity.setSprinting(true);
				break;
			case "turns":
				turn((EnderDragonEntity) entity);
				break;
			case "":
				break;
			default:
				throw new IllegalArgumentException(pose);
		}
		own(entity, values);
		return values;
	}

	private static void stretch(LivingEntity slime, float by, Map<String, float[]> values) throws ReflectiveOperationException {
		set(slime, SlimeEntity.class, by, "stretch", "lastStretch");
		values.put("stretch", new float[] {by});
	}

	private static float eyeLight(LivingEntity entity) {
		return entity.world.getLightLevelWithNeighbours(new BlockPos(entity.x, entity.y + entity.getEyeHeight(), entity.z));
	}

	private static void own(LivingEntity entity, Map<String, float[]> values) {
		if (entity instanceof GuardianEntity) {
			GuardianEntity guardian = (GuardianEntity) entity;
			values.put("guardian", new float[] {guardian.getTailAngle(1.0F), guardian.getSpikesExtension(1.0F)});
		} else if (entity instanceof WitherEntity) {
			WitherEntity wither = (WitherEntity) entity;
			values.put("wither", new float[] {
				wither.getHeadYaw(0) - entity.bodyYaw, wither.getHeadPitch(0),
				wither.getHeadYaw(1) - entity.bodyYaw, wither.getHeadPitch(1),
			});
		} else if (entity instanceof EnderDragonEntity) {
			EnderDragonEntity dragon = (EnderDragonEntity) entity;
			float[] own = new float[1 + SPINE * 2];
			own[0] = dragon.wingPosition;
			for (int i = 0; i < SPINE; i++) {
				double[] segment = dragon.getSegmentProperties(i, 1.0F);
				own[1 + i * 2] = (float) segment[0];
				own[2 + i * 2] = (float) segment[1];
			}
			values.put("dragon", own);
		}
	}

	/** A dragon in a rising turn, in the middle of a wing beat. */
	private static void turn(EnderDragonEntity dragon) {
		dragon.latestSegment = dragon.segmentCircularBuffer.length - 1;
		for (int i = 0; i < dragon.segmentCircularBuffer.length; i++) {
			dragon.segmentCircularBuffer[i][0] = i * 2.5;
			dragon.segmentCircularBuffer[i][1] = 200.0 + i * 0.15;
		}
		dragon.wingPosition = 0.3F;
		dragon.prevWingPosition = 0.3F;
	}

	private static void set(LivingEntity entity, Class<?> owner, Object value, String... names) throws ReflectiveOperationException {
		for (String name : names) {
			field(owner, name).set(entity, value);
		}
	}
}
