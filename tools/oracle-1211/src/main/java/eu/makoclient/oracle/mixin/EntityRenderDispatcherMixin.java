package eu.makoclient.oracle.mixin;

import com.mojang.blaze3d.vertex.PoseStack;
import eu.makoclient.oracle.DrawRecorder;
import net.minecraft.client.renderer.SubmitNodeCollector;
import net.minecraft.client.renderer.entity.EntityRenderDispatcher;
import net.minecraft.client.renderer.entity.state.EntityRenderState;
import net.minecraft.client.renderer.state.CameraRenderState;
import net.minecraft.world.entity.Entity;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(EntityRenderDispatcher.class)
public abstract class EntityRenderDispatcherMixin {
	@Inject(method = "extractEntity", at = @At("RETURN"))
	private void makoOracleExtracted(Entity entity, float partial, CallbackInfoReturnable<EntityRenderState> ci) {
		DrawRecorder.extracted(entity, ci.getReturnValue());
	}

	@Inject(method = "submit", at = @At("HEAD"))
	private void makoOracleBegin(EntityRenderState state, CameraRenderState camera, double x, double y, double z,
			PoseStack pose, SubmitNodeCollector collector, CallbackInfo ci) {
		DrawRecorder.begin(state, camera, x, y, z);
	}

	@Inject(method = "submit", at = @At("RETURN"))
	private void makoOracleEnd(EntityRenderState state, CameraRenderState camera, double x, double y, double z,
			PoseStack pose, SubmitNodeCollector collector, CallbackInfo ci) {
		DrawRecorder.end();
	}
}
