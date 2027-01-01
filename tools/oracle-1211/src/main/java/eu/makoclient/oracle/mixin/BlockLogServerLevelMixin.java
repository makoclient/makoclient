package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.BlockLog;
import java.util.function.BooleanSupplier;
import net.minecraft.core.BlockPos;
import net.minecraft.server.level.ServerLevel;
import net.minecraft.world.entity.Entity;
import net.minecraft.world.level.BlockEventData;
import net.minecraft.world.level.block.Block;
import net.minecraft.world.level.material.Fluid;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ServerLevel.class)
public abstract class BlockLogServerLevelMixin {
	@Inject(method = "tick", at = @At("HEAD"))
	private void makoBlockLogTickStarts(BooleanSupplier supplier, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.tickStarts();
		}
	}

	@Inject(method = "tick", at = @At("RETURN"))
	private void makoBlockLogTickEnds(BooleanSupplier supplier, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.tickEnds();
		}
	}

	@Inject(method = "tickBlock", at = @At("HEAD"))
	private void makoBlockLogBlockStarts(BlockPos pos, Block block, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.runStarts("run", pos, block);
		}
	}

	@Inject(method = "tickBlock", at = @At("RETURN"))
	private void makoBlockLogBlockEnds(BlockPos pos, Block block, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.close("");
		}
	}

	@Inject(method = "tickFluid", at = @At("HEAD"))
	private void makoBlockLogFluidStarts(BlockPos pos, Fluid fluid, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.runStarts("run_fluid", pos, fluid);
		}
	}

	@Inject(method = "tickFluid", at = @At("RETURN"))
	private void makoBlockLogFluidEnds(BlockPos pos, Fluid fluid, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.close("");
		}
	}

	@Inject(method = "tickNonPassenger", at = @At("HEAD"))
	private void makoBlockLogEntityStarts(Entity entity, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.openPart("entity " + BlockLog.entityName(entity));
		}
	}

	@Inject(method = "tickNonPassenger", at = @At("RETURN"))
	private void makoBlockLogEntityEnds(Entity entity, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.close("");
		}
	}

	@Inject(method = "blockEvent", at = @At("HEAD"))
	private void makoBlockLogEventAsked(BlockPos pos, Block block, int a, int b, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.eventAsked(pos, block, a, b);
		}
	}

	@Inject(method = "doBlockEvent", at = @At("HEAD"))
	private void makoBlockLogEventStarts(BlockEventData event, CallbackInfoReturnable<Boolean> cir) {
		if (BlockLog.on(this)) {
			BlockLog.eventStarts(event.pos(), event.block(), event.paramA(), event.paramB());
		}
	}

	@Inject(method = "doBlockEvent", at = @At("RETURN"))
	private void makoBlockLogEventEnds(BlockEventData event, CallbackInfoReturnable<Boolean> cir) {
		if (BlockLog.on(this)) {
			BlockLog.close(cir.getReturnValue() ? "" : "refused");
		}
	}

	@Inject(method = "addFreshEntity", at = @At("HEAD"))
	private void makoBlockLogSpawned(Entity entity, CallbackInfoReturnable<Boolean> cir) {
		if (BlockLog.on(this)) {
			BlockLog.spawned(entity);
		}
	}

	@Inject(method = "levelEvent", at = @At("HEAD"))
	private void makoBlockLogLevelEvent(Entity entity, int type, BlockPos pos, int data, CallbackInfo ci) {
		if (BlockLog.on(this)) {
			BlockLog.levelEvent(type, pos, data);
		}
	}
}
