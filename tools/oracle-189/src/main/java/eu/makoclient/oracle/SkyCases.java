package eu.makoclient.oracle;

import java.util.ArrayList;
import java.util.List;

/** The skies that SkyProbe draws. */
final class SkyCases {
	static final class Case {
		final String name;
		int dimension;
		long time = 6000L;
		int chunks = 8;
		float rain;
		float thunder;
		int flash;
		double y = 70.0;
		float yaw = 30.0F;
		float pitch = -10.0F;
		float light = 1.0F;
		float darkness;
		/** Block at the eyes: nothing, water or lava. */
		int medium;
		int respiration;
		boolean breathing;
		int blind;
		int nightVision;
		int clouds = 2;
		int ticks = 1000;

		private Case(String name) {
			this.name = name;
		}

		private Case at(long time) {
			this.time = time;
			return this;
		}

		private Case look(float yaw, float pitch) {
			this.yaw = yaw;
			this.pitch = pitch;
			return this;
		}

		private Case weather(float rain, float thunder) {
			this.rain = rain;
			this.thunder = thunder;
			return this;
		}

		private Case under(int block) {
			medium = block;
			return this;
		}
	}

	private final List<Case> cases = new ArrayList<>();

	private Case sky(String name) {
		Case sky = new Case(name);
		cases.add(sky);
		return sky;
	}

	static List<Case> all() {
		SkyCases cases = new SkyCases();
		cases.times();
		cases.weather();
		cases.heights();
		cases.clouds();
		cases.fogs();
		cases.dimensions();
		return cases.cases;
	}

	private void times() {
		for (long time : new long[] {0L, 1000L, 6000L, 11800L, 12500L, 13200L, 18000L, 22800L, 23500L}) {
			for (float yaw : new float[] {90.0F, -90.0F}) {
				sky("time" + time + "-" + (int) yaw).at(time).look(yaw, -15.0F);
			}
		}
		for (int day = 0; day < 8; day++) {
			sky("moon" + day).at(18000L + day * 24000L).look(0.0F, -90.0F);
		}
		sky("sun").look(0.0F, -90.0F);
		sky("stars-east").at(18000L).look(-60.0F, -40.0F);
		sky("stars-west").at(20000L).look(110.0F, -35.0F);
		sky("down").look(20.0F, 60.0F);
		sky("level").look(140.0F, 0.0F);
	}

	private void weather() {
		sky("drizzle").weather(0.4F, 0.0F);
		sky("rain").weather(1.0F, 0.0F);
		sky("storm").weather(1.0F, 1.0F);
		sky("rain-dusk").at(12500L).weather(0.6F, 0.0F).look(90.0F, -10.0F);
		sky("rain-night").at(18000L).weather(0.5F, 0.0F).look(0.0F, -60.0F);
		sky("flash").at(18000L).weather(1.0F, 1.0F).flash = 2;
		sky("boss").darkness = 0.7F;
	}

	private void heights() {
		for (double y : new double[] {5.0, 20.0, 40.0, 61.0, 61.9, 100.0, 200.0}) {
			sky("height" + y).look(30.0F, 5.0F).y = y;
			sky("height-down" + y).look(30.0F, 45.0F).y = y;
		}
		for (int chunks : new int[] {4, 12, 16, 32}) {
			sky("chunks" + chunks).look(30.0F, -5.0F).chunks = chunks;
			sky("chunks-down" + chunks).look(30.0F, 20.0F).chunks = chunks;
			sky("chunks-dusk" + chunks).at(12500L).look(90.0F, -5.0F).chunks = chunks;
		}
	}

	private void clouds() {
		for (int mode = 1; mode <= 2; mode++) {
			for (double y : new double[] {70.0, 122.0, 127.5, 129.0, 131.0, 160.0}) {
				Case above = sky("clouds" + mode + "-" + y).look(200.0F, y > 128.0 ? 25.0F : -25.0F);
				above.clouds = mode;
				above.y = y;
				above.ticks = 7777;
			}
			Case dusk = sky("clouds" + mode + "-dusk").at(12700L).look(90.0F, -20.0F);
			dusk.clouds = mode;
			dusk.chunks = 16;
			Case rain = sky("clouds" + mode + "-storm").weather(1.0F, 1.0F).look(0.0F, -30.0F);
			rain.clouds = mode;
			Case far = sky("clouds" + mode + "-far").look(45.0F, -12.0F);
			far.clouds = mode;
			far.chunks = 32;
			Case near = sky("clouds" + mode + "-near").look(45.0F, -12.0F);
			near.clouds = mode;
			near.chunks = 4;
		}
		sky("clouds-late").look(0.0F, -40.0F).ticks = 123456;
	}

	private void fogs() {
		sky("water").under(9).look(0.0F, -50.0F);
		sky("water-day").at(3000L).under(9).look(-90.0F, -30.0F);
		sky("respiration").under(9).respiration = 3;
		sky("breathing").under(9).breathing = true;
		Case both = sky("respiration-breathing").under(9);
		both.respiration = 2;
		both.breathing = true;
		sky("lava").under(11);
		sky("blind").blind = 200;
		sky("blind-end").blind = 8;
		sky("blind-water").under(9).blind = 200;
		sky("night-vision").at(18000L).nightVision = 400;
		sky("night-vision-water").at(18000L).under(9).nightVision = 400;
		sky("dim").light = 0.4F;
	}

	private void dimensions() {
		for (int chunks : new int[] {4, 12, 32}) {
			for (int dimension : new int[] {-1, 1}) {
				Case sky = sky("dimension" + dimension + "-" + chunks);
				sky.dimension = dimension;
				sky.chunks = chunks;
			}
		}
		Case end = sky("end-up").look(0.0F, -70.0F);
		end.dimension = 1;
		Case blind = sky("nether-blind");
		blind.dimension = -1;
		blind.blind = 200;
	}
}
