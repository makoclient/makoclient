package eu.makoclient.oracle;

import com.mojang.blaze3d.platform.GlStateManager;
import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import net.minecraft.client.MinecraftClient;
import net.minecraft.client.render.DiffuseLighting;
import net.minecraft.item.Item;
import net.minecraft.item.ItemStack;
import net.minecraft.nbt.NbtCompound;
import net.minecraft.nbt.NbtList;
import org.lwjgl.opengl.GL11;

/** Draws every item the way menus do, plain and enchanted. See docs/block-mesh-oracle.md. */
final class MenuProbe {
	private static final int SCALE = 2;
	private static final int CELL = 18;
	private static final int COLUMNS = 256 / SCALE / CELL;
	/** Without a fixed picture, or without any in menus. */
	private static final List<Integer> SKIPPED = Arrays.asList(345, 60, 62);
	/** Blocks and items of several layers that nobody can enchant without commands. */
	private static final int[] ALSO_ENCHANTED = {1, 20, 50, 54, 130, 260, 280, 351, 373, 383, 397, 401};

	private final MinecraftClient mc;
	private final DataOutputStream out;
	private final Easel easel;

	private MenuProbe(MinecraftClient mc, DataOutputStream out, Easel easel) {
		this.mc = mc;
		this.out = out;
		this.easel = easel;
	}

	static void record(MinecraftClient mc, File file) throws IOException {
		Easel.record(mc, file, "MKMENU01", (out, easel) -> new MenuProbe(mc, out, easel).all());
	}

	private void all() throws IOException, ReflectiveOperationException {
		List<ItemStack> plain = new ArrayList<>();
		List<ItemStack> enchanted = new ArrayList<>();
		for (Item item : Item.REGISTRY) {
			int id = Item.getRawId(item);
			if (SKIPPED.contains(id)) {
				continue;
			}
			int before = plain.size();
			item.appendItemStacks(item, null, plain);
			if (item.getMaxCount() == 1) {
				enchanted.add(plain.get(before).copy());
			}
		}
		for (int id : ALSO_ENCHANTED) {
			enchanted.add(new ItemStack(Item.byRawId(id), 1, id == 373 ? 8193 : id == 383 ? 50 : 0));
		}
		for (ItemStack stack : enchanted) {
			enchant(stack);
		}
		sheets(plain, false);
		sheets(enchanted, true);
	}

	private static void enchant(ItemStack stack) {
		NbtCompound enchantment = new NbtCompound();
		enchantment.putShort("id", (short) 34);
		enchantment.putShort("lvl", (short) 1);
		NbtList list = new NbtList();
		list.add(enchantment);
		NbtCompound nbt = stack.hasNbt() ? stack.getNbt() : new NbtCompound();
		nbt.put("ench", list);
		stack.setNbt(nbt);
	}

	private void sheets(List<ItemStack> stacks, boolean enchanted) throws IOException, ReflectiveOperationException {
		int size = COLUMNS * COLUMNS;
		for (int from = 0; from < stacks.size(); from += size) {
			List<ItemStack> sheet = stacks.subList(from, Math.min(from + size, stacks.size()));
			out.writeByte(1);
			out.writeBoolean(enchanted);
			out.writeInt(sheet.size());
			for (ItemStack stack : sheet) {
				out.writeInt(Item.getRawId(stack.getItem()));
				out.writeInt(stack.getData());
			}
			draw(sheet);
		}
	}

	private void draw(List<ItemStack> sheet) throws IOException, ReflectiveOperationException {
		easel.begin(new double[] {8.5, 200.0, 8.5}, 4.0, 0.0F, 0.0F);
		mc.gameRenderer.disableLightmap();
		GlStateManager.disableFog();
		GlStateManager.matrixMode(GL11.GL_PROJECTION);
		GlStateManager.pushMatrix();
		GlStateManager.loadIdentity();
		double side = 256.0 / SCALE;
		GlStateManager.ortho(0.0, side, side, 0.0, 1000.0, 3000.0);
		GlStateManager.matrixMode(GL11.GL_MODELVIEW);
		GlStateManager.pushMatrix();
		GlStateManager.loadIdentity();
		GlStateManager.translate(0.0F, 0.0F, -2000.0F);
		DiffuseLighting.enable();
		GlStateManager.enableRescaleNormal();
		for (int i = 0; i < sheet.size(); i++) {
			GlStateManager.color(1.0F, 1.0F, 1.0F, 1.0F);
			mc.getItemRenderer().renderInGuiWithOverrides(sheet.get(i), i % COLUMNS * CELL + 1, i / COLUMNS * CELL + 1);
		}
		GlStateManager.disableRescaleNormal();
		GlStateManager.matrixMode(GL11.GL_PROJECTION);
		GlStateManager.popMatrix();
		GlStateManager.matrixMode(GL11.GL_MODELVIEW);
		GlStateManager.popMatrix();
		easel.finish();
	}
}
