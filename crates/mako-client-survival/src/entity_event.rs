/// Short animation cues a server or the local simulation sends for one entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityEvent {
    Swing,
    Hurt,
    Death,
    Shake,
    Graze,
    Slam,
    Hop,
    Rose,
    /// A squid starts a new stroke.
    Stroke,
}
