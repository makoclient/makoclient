package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.Oracle;
import net.minecraft.client.sound.SoundInstance;
import net.minecraft.client.sound.SoundSystem;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;

@Mixin(SoundSystem.class)
public abstract class SoundSystemMixin {
	@Inject(method = "play(Lnet/minecraft/client/sound/SoundInstance;)V", at = @At("HEAD"))
	private void makoOraclePlay(SoundInstance sound, CallbackInfo ci) {
		Oracle.get().soundPlayed(sound);
		eu.makoclient.oracle.ParticleProbe.sound(sound);
		eu.makoclient.oracle.SpawnProbe.sound(sound);
	}
}
