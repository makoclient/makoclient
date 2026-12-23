package eu.makoclient.oracle.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import eu.makoclient.oracle.DrawRecorder;
import java.util.List;
import net.minecraft.client.model.Model;
import net.minecraft.client.model.geom.ModelPart;
import net.minecraft.client.renderer.SubmitNodeCollection;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.block.model.BakedQuad;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.feature.ModelFeatureRenderer;
import net.minecraft.client.renderer.item.ItemStackRenderState;
import net.minecraft.client.renderer.rendertype.RenderType;
import net.minecraft.client.renderer.texture.TextureAtlasSprite;
import net.minecraft.world.item.ItemDisplayContext;
import org.joml.Quaternionf;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(SubmitNodeCollection.class)
public abstract class SubmitNodeCollectionMixin {
	@Inject(method = "submitModel", at = @At("HEAD"))
	private <S> void makoOracleModel(Model<? super S> model, S state, PoseStack pose, RenderType type, int light,
			int overlay, int tint, TextureAtlasSprite sprite, int outline,
			ModelFeatureRenderer.CrumblingOverlay crumbling, CallbackInfo ci) {
		if (!DrawRecorder.recording()) {
			return;
		}
		DrawRecorder.call("model " + model.getClass().getSimpleName(), String.valueOf(type), pose, light, overlay,
				tint);
	}

	@Inject(method = "submitModelPart", at = @At("HEAD"))
	private void makoOraclePart(ModelPart part, PoseStack pose, RenderType type, int light, int overlay,
			TextureAtlasSprite sprite, boolean sheeted, boolean foil, int tint,
			ModelFeatureRenderer.CrumblingOverlay crumbling, int outline, CallbackInfo ci) {
		if (!DrawRecorder.recording()) {
			return;
		}
		DrawRecorder.call("part", String.valueOf(type), pose, light, overlay, tint);
	}

	@Inject(method = "submitCustomGeometry", at = @At("HEAD"))
	private void makoOracleGeometry(PoseStack pose, RenderType type,
			SubmitNodeCollector.CustomGeometryRenderer geometry, CallbackInfo ci) {
		if (!DrawRecorder.recording()) {
			return;
		}
		DrawRecorder.call("geometry", String.valueOf(type), pose, 0, 0, -1);
	}

	@Inject(method = "submitItem", at = @At("HEAD"))
	private void makoOracleItem(PoseStack pose, ItemDisplayContext context, int light, int overlay, int outline,
			int[] tints, List<BakedQuad> quads, RenderType type, ItemStackRenderState.FoilType foil,
			CallbackInfo ci) {
		if (!DrawRecorder.recording()) {
			return;
		}
		String sprite = quads.isEmpty() ? "" : String.valueOf(quads.get(0).sprite().contents().name());
		DrawRecorder.call("item " + context + " " + sprite + " foil " + foil, String.valueOf(type), pose, light,
				overlay, -1);
	}

	@Inject(method = "submitFlame", at = @At("HEAD"))
	private void makoOracleFlame(PoseStack pose, EntityRenderState state, Quaternionf rotation, CallbackInfo ci) {
		if (DrawRecorder.recording()) {
			DrawRecorder.note("flame", pose);
		}
	}
}
