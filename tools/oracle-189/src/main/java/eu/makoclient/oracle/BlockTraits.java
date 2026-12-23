package eu.makoclient.oracle;

import java.io.File;
import java.io.IOException;
import java.io.PrintWriter;
import net.minecraft.block.Block;

/** Writes the properties of every block that decide how it is lit, culled and layered, one tab separated line per id. */
final class BlockTraits {
	private BlockTraits() {
	}

	static void write(File target) throws IOException {
		try (PrintWriter out = new PrintWriter(target, "UTF-8")) {
			out.println("id\tname\topacity\temission\tneighbour_light\tclear_material\topaque_cube\tnormal_cube\tfull_cube\tocclusion\tlayer\toffset");
			for (int id = 1; id < 256; id++) {
				Block block = Block.getById(id);
				if (block == null || Block.getIdByBlock(block) != id) {
					continue;
				}
				out.println(id + "\t" + Block.REGISTRY.getIdentifier(block) + "\t" + block.getOpacity() + "\t" + block.getLightLevel()
					+ "\t" + block.usesNeighbourLight() + "\t" + block.isTranslucent() + "\t" + block.hasTransparency()
					+ "\t" + block.isNormalBlock() + "\t" + block.renderAsNormalBlock() + "\t" + block.getAmbientOcclusionLightLevel()
					+ "\t" + block.getRenderLayerType() + "\t" + block.getOffsetType());
			}
		}
	}
}
