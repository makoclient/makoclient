//! In a crowd the models and the labels are built at the same time, on two cores. Each fills a mesh
//! of its own, in the order it always has. The labels stay on the calling thread, whose thread
//! locals hold the nick and the key names that texts are written with.

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use mako_render::badge::Badge;
use mako_world_v774::{Entity, Motions, World};
use rayon::{ThreadPool, ThreadPoolBuilder};
use rustc_hash::FxHashSet;

use super::cosmetics::badge_of;
use super::{DrawRange, EntitiesV774Client, reach_of};

/// Fewer entities than this, or labels that take less time than this, are built one after the
/// other: waking a second core costs about as much as it saves.
const SPLIT_FROM: usize = 128;
const SPLIT_FROM_LABELS: Duration = Duration::from_micros(60);

static HELPER: LazyLock<Option<ThreadPool>> = LazyLock::new(|| {
    if std::thread::available_parallelism().map_or(1, usize::from) < 3 {
        return None;
    }
    ThreadPoolBuilder::new()
        .num_threads(1)
        .thread_name(|_| "entity-models".into())
        .build()
        .ok()
});

pub fn worth_splitting(entities: usize, last_labels: Duration) -> bool {
    entities >= SPLIT_FROM && last_labels >= SPLIT_FROM_LABELS
}

pub fn run<R>(split: bool, models: impl FnOnce() + Send, labels: impl FnOnce() -> R) -> R {
    match HELPER.as_ref().filter(|_| split) {
        Some(helper) => helper.in_place_scope(|scope| {
            scope.spawn(|_| models());
            labels()
        }),
        None => {
            models();
            labels()
        }
    }
}

/// What [`LabelView`] borrows, kept from frame to frame.
#[derive(Debug, Default)]
pub struct LabelFrame {
    mako: FxHashSet<u128>,
    fuses: Vec<([f64; 3], f32)>,
}

/// What the labels read of the entities, while the models are being drawn from them.
pub struct LabelView<'a> {
    pub motions: Arc<Motions>,
    pub fuses: &'a [([f64; 3], f32)],
    mako: &'a FxHashSet<u128>,
    cosmetics_allowed: bool,
    draw_range: DrawRange,
    scale_attribute: Option<i32>,
}

impl LabelView<'_> {
    pub fn draw_reach(&self, world: &World, entity: &Entity, name: &str) -> f64 {
        reach_of(self.draw_range, self.scale_attribute, world, entity, name)
    }

    pub fn badge(&self, uuid: u128, own: bool) -> Badge {
        badge_of(
            self.cosmetics_allowed,
            own || self.mako.contains(&uuid),
            uuid,
        )
    }
}

impl EntitiesV774Client {
    /// To be taken after [`Self::advance`] and dropped before the next one.
    pub fn label_view<'a>(
        &self,
        world: &World,
        frame: &'a mut LabelFrame,
        fuses: bool,
    ) -> LabelView<'a> {
        frame.mako.clear();
        frame.mako.extend(self.cosmetics.mako_players());
        frame.fuses.clear();
        if fuses {
            frame.fuses.extend(self.fuses(world));
        }
        LabelView {
            motions: Arc::clone(&self.motions),
            fuses: &frame.fuses,
            mako: &frame.mako,
            cosmetics_allowed: self.cosmetics.allowed,
            draw_range: self.draw_range,
            scale_attribute: self.scale_attribute,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_labels_stay_on_this_thread_and_a_small_crowd_stays_on_one() {
        let here = std::thread::current().id();
        for split in [false, true] {
            let mut models = None;
            let labels = run(
                split,
                || models = Some(std::thread::current().id()),
                || std::thread::current().id(),
            );
            assert_eq!(labels, here);
            let elsewhere = split && HELPER.is_some();
            assert_eq!(models.map(|models| models != here), Some(elsewhere));
        }
        assert!(worth_splitting(SPLIT_FROM, SPLIT_FROM_LABELS));
        assert!(!worth_splitting(SPLIT_FROM - 1, SPLIT_FROM_LABELS));
        assert!(!worth_splitting(SPLIT_FROM, SPLIT_FROM_LABELS / 2));
    }
}
