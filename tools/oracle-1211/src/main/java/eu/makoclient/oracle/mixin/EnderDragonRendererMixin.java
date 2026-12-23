package eu.makoclient.oracle.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import eu.makoclient.oracle.ModelRecorder;
import net.minecraft.client.model.monster.dragon.EnderDragonModel;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.EnderDragonRenderer;
import net.minecraft.client.renderer.entity.state.EnderDragonRenderState;
import net.minecraft.client.renderer.state.CameraRenderState;
import net.minecraft.world.entity.boss.enderdragon.EnderDragon;
import org.spongepowered.asm.mixin.Final;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

/** The dragon's renderer is not a living entity one, so the model recorder needs its own hooks. */
@Mixin(EnderDragonRenderer.class)
public abstract class EnderDragonRendererMixin {
	@Shadow
	@Final
	private EnderDragonModel model;

	@Inject(method = "extractRenderState(Lnet/minecraft/world/entity/boss/enderdragon/EnderDragon;Lnet/minecraft/client/renderer/entity/state/EnderDragonRenderState;F)V", at = @At("TAIL"))
	private void makoOracleExtracted(EnderDragon entity, EnderDragonRenderState state, float partial,
			CallbackInfo ci) {
		ModelRecorder.extracted(entity, state, partial);
	}

	@Inject(method = "submit(Lnet/minecraft/client/renderer/entity/state/EnderDragonRenderState;Lcom/mojang/blaze3d/vertex/PoseStack;Lnet/minecraft/client/renderer/SubmitNodeCollector;Lnet/minecraft/client/renderer/state/CameraRenderState;)V",
			at = @At(value = "INVOKE", target = "Lcom/mojang/blaze3d/vertex/PoseStack;popPose()V", ordinal = 0))
	private void makoOracleDrawn(EnderDragonRenderState state, PoseStack pose, SubmitNodeCollector collector,
			CameraRenderState camera, CallbackInfo ci) {
		ModelRecorder.drawn(state, model, pose);
	}
}
