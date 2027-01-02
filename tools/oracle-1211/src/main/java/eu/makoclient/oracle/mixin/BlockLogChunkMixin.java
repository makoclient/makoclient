package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.BlockLog;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.chunk.LevelChunk;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.Shadow;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(LevelChunk.class)
public abstract class BlockLogChunkMixin {
	@Shadow
	public abstract Level getLevel();

	@Inject(method = "setBlockState", at = @At("HEAD"))
	private void makoBlockLogChunkSet(BlockPos pos, BlockState state, int third, CallbackInfoReturnable<BlockState> cir) {
		if (BlockLog.on(getLevel())) {
			BlockLog.chunkSet(pos, state, third);
		}
	}
}
