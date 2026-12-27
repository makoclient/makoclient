package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.NetSession;
import java.util.UUID;
import net.minecraft.util.SignatureValidator;
import net.minecraft.world.entity.player.ProfilePublicKey;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

/**
 * The fixture server has no account, so nobody signs its players' chat certificates. Against that
 * server the recorder takes them as they are; the game still checks every message itself.
 */
@Mixin(ProfilePublicKey.class)
public class ProfilePublicKeyMixin {
	@Inject(method = "createValidated", at = @At("HEAD"), cancellable = true)
	private static void makoOracleFixtureKey(SignatureValidator validator, UUID player, ProfilePublicKey.Data data,
			CallbackInfoReturnable<ProfilePublicKey> info) {
		if (NetSession.takesFixtureKeys()) {
			info.setReturnValue(new ProfilePublicKey(data));
		}
	}
}
