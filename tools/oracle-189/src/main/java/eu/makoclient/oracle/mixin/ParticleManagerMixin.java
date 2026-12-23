package eu.makoclient.oracle.mixin;

import eu.makoclient.oracle.ParticleProbe;
import eu.makoclient.oracle.Oracle;
import eu.makoclient.oracle.SpawnProbe;
import net.minecraft.client.particle.Particle;
import net.minecraft.client.particle.ParticleManager;
import org.spongepowered.asm.mixin.Mixin;
import org.spongepowered.asm.mixin.injection.At;
import org.spongepowered.asm.mixin.injection.Inject;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfo;
import org.spongepowered.asm.mixin.injection.callback.CallbackInfoReturnable;

@Mixin(ParticleManager.class)
public abstract class ParticleManagerMixin {
	@Inject(method = "addParticle(Lnet/minecraft/client/particle/Particle;)V", at = @At("HEAD"))
	private void makoOracleParticle(Particle particle, CallbackInfo ci) {
		ParticleProbe.added(particle);
		Oracle.get().addedHitParticle(particle);
	}

	@Inject(method = "addParticle(IDDDDDD[I)Lnet/minecraft/client/particle/Particle;", at = @At("HEAD"))
	private void makoOracleSpawn(int id, double x, double y, double z, double vx, double vy, double vz, int[] data, CallbackInfoReturnable<Particle> ci) {
		SpawnProbe.particle(id, x, y, z, vx, vy, vz);
	}
}
