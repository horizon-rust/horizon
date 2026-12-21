package dev.horizonlab.parity;

import java.io.*;
import java.nio.file.*;
import java.text.DecimalFormat;
import java.text.DecimalFormatSymbols;
import java.util.*;

/**
 * Oracle for the AppleSkin 26.3 port: AppleSkin's own arithmetic, run over the port's cases.
 *
 * Every number below is copied from the mod's sources, not from the port:
 * {@code squeek/appleskin/helpers/FoodHelper.java} ({@code getEstimatedHealthIncrement} and its
 * regeneration simulation), {@code client/HUDOverlayHandler.java} ({@code OffsetsCache.generate}
 * and {@code onClientTick}'s flash), {@code client/TooltipOverlayHandler.java}
 * ({@code FoodOverlay}'s constructor) and {@code client/DebugInfoHudEntry.java} (the line and
 * its three {@code DecimalFormat} patterns). Nothing here needs Minecraft: the port's inputs are
 * plain numbers, and AppleSkin's formulas take nothing else.
 *
 * Lines in, lines out, {@code key=value} tokens, every float as the hex of its
 * {@code Float.floatToIntBits} so both sides compare exactly. See
 * {@code tools/test_appleskin_parity.py} for the format.
 */
public final class AppleSkinOracle {
	static final float MAX_EXHAUSTION = 4.0F;
	static final float REGEN_EXHAUSTION_INCREMENT = 6.0F;

	static float fl(String text) {
		return Float.intBitsToFloat((int) Long.parseLong(text, 16));
	}

	static String bits(float value) {
		return Long.toHexString(Integer.toUnsignedLong(Float.floatToIntBits(value)));
	}

	/** `FoodHelper.getEstimatedHealthIncrement(foodLevel, saturationLevel, exhaustionLevel)`. */
	static float simulate(int foodLevel, float saturationLevel, float exhaustionLevel) {
		float health = 0;
		if (!Float.isFinite(exhaustionLevel) || !Float.isFinite(saturationLevel))
			return 0;
		while (foodLevel >= 18) {
			while (exhaustionLevel > MAX_EXHAUSTION) {
				exhaustionLevel -= MAX_EXHAUSTION;
				if (saturationLevel > 0)
					saturationLevel = Math.max(saturationLevel - 1, 0);
				else
					foodLevel -= 1;
			}
			if (foodLevel >= 20 && Float.compare(saturationLevel, Float.MIN_NORMAL) > 0) {
				float limitedSaturationLevel = Math.min(saturationLevel, REGEN_EXHAUSTION_INCREMENT);
				float exhaustionUntilAboveMax = Math.nextUp(MAX_EXHAUSTION) - exhaustionLevel;
				int numIterationsUntilAboveMax = Math.max(1, (int) Math.ceil(exhaustionUntilAboveMax / limitedSaturationLevel));
				health += (limitedSaturationLevel / REGEN_EXHAUSTION_INCREMENT) * numIterationsUntilAboveMax;
				exhaustionLevel += limitedSaturationLevel * numIterationsUntilAboveMax;
			} else if (foodLevel >= 18) {
				health += 1;
				exhaustionLevel += REGEN_EXHAUSTION_INCREMENT;
			}
		}
		return health;
	}

	/** `FoodHelper.getEstimatedHealthIncrement(Player, ConsumableFood)`. */
	static float estimated(boolean hurt, int food, float saturation, float exhaustion,
			int nutrition, float foodSaturation, boolean naturalRegeneration, float[][] effects) {
		if (!hurt)
			return 0;
		int foodLevel = Math.min(food + nutrition, 20);
		float healthIncrement = 0;
		if (foodLevel >= 18.0F && naturalRegeneration) {
			float saturationLevel = Math.min(saturation + foodSaturation, (float) foodLevel);
			healthIncrement = simulate(foodLevel, saturationLevel, exhaustion);
		}
		// One pass per consumed effect group; a group's REGENERATION ends that group only.
		for (float[] group : effects) {
			for (int i = 0; i < group.length; i += 3) {
				if ((int) group[i] == 1) {
					int amplifier = (int) group[i + 2];
					int duration = (int) group[i + 1];
					healthIncrement += (float) Math.floor(duration / Math.max(50 >> amplifier, 1));
					break;
				}
			}
		}
		return healthIncrement;
	}

	/** `TooltipOverlayHandler.FoodOverlay`'s constructor: the two bar counts and their labels. */
	static String[] bars(int defaultNutrition, float defaultSaturation, int modifiedNutrition, float modifiedSaturation) {
		int biggestHunger = Math.max(defaultNutrition, modifiedNutrition);
		float biggestSaturationIncrement = Math.max(defaultSaturation, modifiedSaturation);
		int hungerBars = (int) Math.ceil(Math.abs(biggestHunger) / 2f);
		String hungerBarsText = "-";
		if (hungerBars > 10) {
			hungerBarsText = "x" + ((biggestHunger < 0 ? -1 : 1) * hungerBars);
			hungerBars = 1;
		}
		int saturationBars = (int) Math.ceil(Math.abs(biggestSaturationIncrement) / 2f);
		String saturationBarsText = "-";
		if (saturationBars > 10 || saturationBars == 0) {
			saturationBarsText = "x" + ((biggestSaturationIncrement < 0 ? -1 : 1) * saturationBars);
			saturationBars = 1;
		}
		return new String[] {Integer.toString(hungerBars), hungerBarsText, Integer.toString(saturationBars), saturationBarsText};
	}

	/** `HUDOverlayHandler.OffsetsCache.generate`, health row and hunger row together. */
	static String offsets(int tick, float maxHealth, float absorptionHealth, float health, int food,
			float saturation, boolean animations) {
		int preferHealthBars = 10;
		int preferFoodBars = 10;
		float absorption = (float) Math.ceil(absorptionHealth);
		int healthBars = (int) Math.ceil((maxHealth + absorption) / 2.0F);
		if (healthBars < 0 || healthBars > 1000)
			healthBars = 0;
		int healthRows = (int) Math.ceil((float) healthBars / (float) preferHealthBars);
		int healthRowHeight = Math.max(10 - (healthRows - 2), 3);
		boolean shouldAnimatedHealth = false;
		boolean shouldAnimatedFood = false;
		if (animations) {
			shouldAnimatedFood = saturation <= 0.0F && tick % (food * 3 + 1) == 0;
			shouldAnimatedHealth = Math.ceil(health) <= 4;
		}
		Random random = new Random();
		random.setSeed((long) (tick * 312871));
		StringBuilder healthText = new StringBuilder();
		for (int i = healthBars - 1; i >= 0; --i) {
			int row = (int) Math.ceil((float) (i + 1) / (float) preferHealthBars) - 1;
			int x = i % preferHealthBars * 8;
			int y = -(row * healthRowHeight);
			if (shouldAnimatedHealth)
				y += random.nextInt(2);
			healthText.append(healthText.isEmpty() ? "" : ";").append(x).append(",").append(y);
		}
		StringBuilder foodText = new StringBuilder();
		for (int i = 0; i < preferFoodBars; ++i) {
			int x = -(i * 8) - 9;
			int y = 0;
			if (shouldAnimatedFood)
				y += random.nextInt(3) - 1;
			foodText.append(foodText.isEmpty() ? "" : ";").append(x).append(",").append(y);
		}
		return healthText + " " + foodText;
	}

	/** `HUDOverlayHandler.onClientTick`'s triangle wave, sampled at each listed client tick. */
	static String flash(int[] ticks, float maxAlpha) {
		float unclamped = 0F;
		float alpha = 0F;
		byte dir = 1;
		StringBuilder text = new StringBuilder();
		int sampled = 0;
		int last = ticks.length == 0 ? -1 : ticks[ticks.length - 1];
		for (int step = 0; step <= last; step++) {
			if (step > 0) {
				unclamped += dir * 0.125F;
				if (unclamped >= 1.5F)
					dir = -1;
				else if (unclamped <= -0.5F)
					dir = 1;
				alpha = Math.max(0F, Math.min(1F, unclamped)) * Math.max(0F, Math.min(1F, maxAlpha));
			}
			while (sampled < ticks.length && ticks[sampled] == step) {
				text.append(text.isEmpty() ? "" : ";").append(bits(alpha));
				sampled++;
			}
		}
		return text.isEmpty() ? "-" : text.toString();
	}

	/** `DebugInfoHudEntry.display`'s line, in its three `DecimalFormat` patterns. */
	static String debugLine(int food, float saturation, float exhaustion) {
		DecimalFormatSymbols symbols = DecimalFormatSymbols.getInstance(Locale.ROOT);
		DecimalFormat saturationDF = new DecimalFormat("#.##", symbols);
		DecimalFormat exhaustionValDF = new DecimalFormat("0.00", symbols);
		DecimalFormat exhaustionMaxDF = new DecimalFormat("#.##", symbols);
		return "hunger: " + food + ", sat: " + saturationDF.format(saturation) + ", exh: "
				+ exhaustionValDF.format(exhaustion) + "/" + exhaustionMaxDF.format(MAX_EXHAUSTION);
	}

	public static void main(String[] args) throws Exception {
		Path inputs = Path.of(args[0]);
		Path output = Path.of(args[1]);
		try (PrintWriter out = new PrintWriter(Files.newBufferedWriter(output));
				BufferedReader in = Files.newBufferedReader(inputs)) {
			for (String line : (Iterable<String>) in.lines()::iterator) {
				Map<String, String> f = new HashMap<>();
				for (String token : line.trim().split(" "))
					if (!token.isEmpty()) {
						int at = token.indexOf('=');
						f.put(token.substring(0, at), token.substring(at + 1));
					}
				int nutrition = Integer.parseInt(f.get("nutrition"));
				float foodSaturation = fl(f.get("saturation"));
				float health = fl(f.get("health"));
				float maxHealth = fl(f.get("maxhealth"));
				// `player.isHurt()`: alive, and below the maximum.
				boolean hurt = health > 0 && health < maxHealth;
				float exhaustion = fl(f.get("exh"));
				int food = Integer.parseInt(f.get("food"));
				boolean naturalRegeneration = f.get("naturalregen").equals("1");
				// Each effect becomes {is_regeneration, duration, amplifier}.
				String spec = f.get("effects");
				List<float[]> groups = new ArrayList<>();
				if (!spec.equals("-"))
					for (String group : spec.split("/")) {
						List<Float> flat = new ArrayList<>();
						for (String effect : group.split(",")) {
							String[] parts = effect.split(":");
							String id = parts[0] + ":" + parts[1];
							flat.add(id.equals("minecraft:regeneration") ? 1F : 0F);
							flat.add((float) Integer.parseInt(parts[2]));
							flat.add((float) Integer.parseInt(parts[3]));
						}
						float[] array = new float[flat.size()];
						for (int i = 0; i < array.length; i++)
							array[i] = flat.get(i);
						groups.add(array);
					}
				float[][] effects = groups.toArray(new float[0][]);
				String[] bars = bars(nutrition, foodSaturation, nutrition, foodSaturation);
				String[] offsets = offsets(Integer.parseInt(f.get("tick")), maxHealth, fl(f.get("absorption")),
						health, food, fl(f.get("player_sat")), f.get("animations").equals("1")).split(" ");
				String flashSpec = f.get("flashticks");
				int[] ticks = flashSpec.equals("-") ? new int[0]
						: Arrays.stream(flashSpec.split(",")).mapToInt(Integer::parseInt).toArray();
				StringBuilder text = new StringBuilder();
				text.append("index=").append(f.get("index"));
				text.append(" estimated=").append(bits(estimated(hurt, food, fl(f.get("player_sat")), exhaustion,
						nutrition, foodSaturation, naturalRegeneration, effects)));
				text.append(" healthoffsets=").append(offsets[0].isEmpty() ? "-" : offsets[0]);
				text.append(" foodoffsets=").append(offsets[1]);
				text.append(" hungerbars=").append(bars[0]).append(" hungerbarstext=").append(bars[1]);
				text.append(" saturationbars=").append(bars[2]).append(" saturationbarstext=").append(bars[3]);
				text.append(" flash=").append(flash(ticks, fl(f.get("maxflash"))));
				text.append(" debug=").append(debugLine(food, fl(f.get("player_sat")), exhaustion).replace(' ', '_'));
				out.println(text);
			}
		}
	}
}
