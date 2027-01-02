package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.BlockLog;
import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.material.FluidState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(FluidState.class)
public abstract class BlockLogFluidMixin {
	@Inject(method = "randomTick", at = @At("HEAD"))
	private void makoBlockLogRandomStarts(ServerLevel level, BlockPos pos, RandomSource random, CallbackInfo ci) {
		if (BlockLog.on(level)) {
			BlockLog.runStarts("random_fluid", pos, ((FluidState) (Object) this).getType());
		}
	}

	@Inject(method = "randomTick", at = @At("RETURN"))
	private void makoBlockLogRandomEnds(ServerLevel level, BlockPos pos, RandomSource random, CallbackInfo ci) {
		if (BlockLog.on(level)) {
			BlockLog.close("");
		}
	}
}
