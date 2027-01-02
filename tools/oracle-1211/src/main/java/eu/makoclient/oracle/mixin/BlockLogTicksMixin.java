package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.BlockLog;
import net.minecraft.world.ticks.LevelTicks;
import net.minecraft.world.ticks.ScheduledTick;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(LevelTicks.class)
public abstract class BlockLogTicksMixin {
	@Inject(method = "schedule", at = @At("HEAD"))
	private void makoBlockLogAsked(ScheduledTick<?> asked, CallbackInfo ci) {
		BlockLog.asked((LevelTicks<?>) (Object) this, asked);
	}
}
