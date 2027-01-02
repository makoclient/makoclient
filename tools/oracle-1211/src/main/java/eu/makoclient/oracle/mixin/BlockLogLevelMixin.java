package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.BlockLog;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.state.BlockState;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(Level.class)
public abstract class BlockLogLevelMixin {
	private static final String SET = "setBlock(Lnet/minecraft/core/BlockPos;Lnet/minecraft/world/level/block/state/BlockState;II)Z";

	@Inject(method = SET, at = @At("HEAD"))
	private void makoBlockLogSetStarts(BlockPos pos, BlockState state, int flags, int fourth, CallbackInfoReturnable<Boolean> cir) {
		if (BlockLog.on(this)) {
			BlockLog.setStarts(pos, state, flags);
		}
	}

	@Inject(method = SET, at = @At("RETURN"))
	private void makoBlockLogSetEnds(BlockPos pos, BlockState state, int flags, int fourth, CallbackInfoReturnable<Boolean> cir) {
		if (BlockLog.on(this)) {
			BlockLog.setEnds(cir.getReturnValue());
		}
	}

	@Inject(method = "tickBlockEntities", at = @At("HEAD"))
	private void makoBlockLogBlockEntitiesStart(CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.openPart("block_entities");
		}
	}

	@Inject(method = "tickBlockEntities", at = @At("RETURN"))
	private void makoBlockLogBlockEntitiesEnd(CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.close("");
		}
	}
}
