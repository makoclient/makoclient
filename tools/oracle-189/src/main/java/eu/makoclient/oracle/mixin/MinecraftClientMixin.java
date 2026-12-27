package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.Bench;
import eu.makoclient.oracle.Oracle;
import net.minecraft.client.MinecraftClient;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(MinecraftClient.class)
public abstract class MinecraftClientMixin {
	@Inject(method = "runGameLoop", at = @At("HEAD"))
	private void makoBenchFrame(CallbackInfo ci) {
		Bench.beforeFrame((MinecraftClient) (Object) this);
		eu.makoclient.oracle.Shot.beforeFrame((MinecraftClient) (Object) this);
		eu.makoclient.oracle.ParticleProbe.beforeFrame((MinecraftClient) (Object) this);
		eu.makoclient.oracle.HandProbe.beforeFrame((MinecraftClient) (Object) this);
	}

	@Inject(method = "getTime", at = @At("HEAD"), cancellable = true)
	private static void makoStopTime(CallbackInfoReturnable<Long> cir) {
		long time = eu.makoclient.oracle.Easel.stoppedTime();
		if (time >= 0L) {
			cir.setReturnValue(time);
		}
	}

	@Inject(method = "tick", at = @At("HEAD"))
	private void makoOracleBeforeTick(CallbackInfo ci) {
		eu.makoclient.oracle.MeshProbe.beforeTick((MinecraftClient) (Object) this);
		Oracle.get().beforeTick((MinecraftClient) (Object) this);
		Bench.beforeTick((MinecraftClient) (Object) this);
	}

	@Inject(method = "tick", at = @At("TAIL"))
	private void makoOracleAfterTick(CallbackInfo ci) {
		Oracle.get().afterTick((MinecraftClient) (Object) this);
	}
}
