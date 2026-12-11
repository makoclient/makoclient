package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.Oracle;
import net.minecraft.client.multiplayer.ClientPacketListener;
import net.minecraft.network.protocol.game.ClientboundSetEntityMotionPacket;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(ClientPacketListener.class)
public abstract class ClientPacketListenerMixin {
	@Inject(method = "handleSetEntityMotion", at = @At("HEAD"))
	private void makoOracleBeforeMotion(ClientboundSetEntityMotionPacket packet, CallbackInfo ci) {
		Oracle.get().beforeMotion();
	}

	@Inject(method = "handleSetEntityMotion", at = @At("TAIL"))
	private void makoOracleAfterMotion(ClientboundSetEntityMotionPacket packet, CallbackInfo ci) {
		Oracle.get().afterMotion();
	}
}
