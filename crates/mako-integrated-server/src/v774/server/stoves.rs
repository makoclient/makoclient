use mako_protocol::v774::play::BlockPos;

use super::State;
use crate::v774::furnace::Cooker;
use crate::v774::session::{Output, Phase};

impl State {
    pub(super) fn tick_stoves(&mut self) {
        let keys = self
            .config
            .chests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .stove_keys();
        if keys.is_empty() {
            return;
        }
        let reach = f64::from(self.config.simulation().max(2) + 1) * 16.0;
        let centres: Vec<[f64; 3]> = self
            .peers
            .values()
            .filter(|peer| peer.session.phase() == Phase::Play)
            .map(|peer| peer.session.position())
            .collect();
        for (x, y, z) in keys {
            let near = centres.iter().any(|centre| {
                (centre[0] - f64::from(x)).abs() <= reach
                    && (centre[2] - f64::from(z)).abs() <= reach
            });
            if !near {
                continue;
            }
            let Some(state) = self.world.block(x, y, z) else {
                continue;
            };
            let Some(cooker) = self.config.blocks.short_name(state).and_then(Cooker::of) else {
                continue;
            };
            let lit = self
                .config
                .chests
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .tick_stove((x, y, z), cooker, &self.config.recipes, &self.config.items);
            let wanted = if lit { "true" } else { "false" };
            if self.config.blocks.property(state, "lit") == Some(wanted) {
                continue;
            }
            if let Some(turned) = self.config.blocks.with_property(state, "lit", wanted) {
                drop(self.set_block(BlockPos { x, y, z }, turned));
            }
        }
        for peer in self.peers.values_mut() {
            let mut out = Output::default();
            if let Err(error) = peer.session.sync_stove(&mut out) {
                log::warn!("cannot show a furnace: {error}");
            }
            for payload in out.own {
                let _ = peer.tx.send(payload);
            }
        }
    }
}
