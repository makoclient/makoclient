package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.BlockLog;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.util.RandomSource;
import net.minecraft.world.level.Level;
import net.minecraft.world.level.LevelReader;
import net.minecraft.world.level.ScheduledTickAccess;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.block.state.BlockBehaviour;
import net.minecraft.world.level.block.state.BlockState;
import net.minecraft.world.level.redstone.Orientation;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(BlockBehaviour.BlockStateBase.class)
public abstract class BlockLogStateMixin {
	@Inject(method = "randomTick", at = @At("HEAD"))
	private void makoBlockLogRandomStarts(ServerLevel level, BlockPos pos, RandomSource random, CallbackInfo ci) {
		if (BlockLog.on(level)) {
			BlockLog.runStarts("random", pos, ((BlockState) (Object) this).getBlock());
		}
	}

	@Inject(method = "randomTick", at = @At("RETURN"))
	private void makoBlockLogRandomEnds(ServerLevel level, BlockPos pos, RandomSource random, CallbackInfo ci) {
		if (BlockLog.on(level)) {
			BlockLog.close("");
		}
	}

	@Inject(method = "handleNeighborChanged", at = @At("HEAD"))
	private void makoBlockLogUpdateStarts(Level level, BlockPos pos, Block block, Orientation orientation, boolean fifth, CallbackInfo ci) {
		if (BlockLog.on(level)) {
			BlockLog.updateStarts(pos, block);
		}
	}

	@Inject(method = "handleNeighborChanged", at = @At("RETURN"))
	private void makoBlockLogUpdateEnds(Level level, BlockPos pos, Block block, Orientation orientation, boolean fifth, CallbackInfo ci) {
		if (BlockLog.on(level)) {
			BlockLog.close("");
		}
	}

	@Inject(method = "updateShape", at = @At("HEAD"))
	private void makoBlockLogShapeStarts(LevelReader level, ScheduledTickAccess access, BlockPos pos, Direction direction,
			BlockPos fifth, BlockState sixth, RandomSource random, CallbackInfoReturnable<BlockState> cir) {
		if (BlockLog.on(level)) {
			BlockLog.shapeStarts(pos, direction);
		}
	}

	@Inject(method = "updateShape", at = @At("RETURN"))
	private void makoBlockLogShapeEnds(LevelReader level, ScheduledTickAccess access, BlockPos pos, Direction direction,
			BlockPos fifth, BlockState sixth, RandomSource random, CallbackInfoReturnable<BlockState> cir) {
		if (BlockLog.on(level)) {
			BlockLog.shapeEnds((BlockState) (Object) this, cir.getReturnValue());
		}
	}
}
