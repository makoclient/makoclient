use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

static START: OnceLock<Instant> = OnceLock::new();

pub fn begin() {
    let _ = START.set(Instant::now());
}

/// The time between `sent`, the launcher's clock in Unix milliseconds, and `now`.
pub fn since_spawn(sent: &str, now: SystemTime) -> Option<Duration> {
    let sent = Duration::from_millis(sent.parse().ok()?);
    now.duration_since(SystemTime::UNIX_EPOCH)
        .ok()?
        .checked_sub(sent)
}

/// How long the program runs already.
pub fn elapsed() -> Duration {
    START.get_or_init(Instant::now).elapsed()
}

pub fn mark(stage: &str) {
    if let Some(start) = START.get() {
        log::info!(
            "startup {:.1} ms: {stage}",
            start.elapsed().as_secs_f64() * 1000.0
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_since_the_launcher_started_the_game() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_millis(5_000);
        assert_eq!(since_spawn("4200", now), Some(Duration::from_millis(800)));
        assert_eq!(since_spawn("6000", now), None);
        assert_eq!(since_spawn("soon", now), None);
    }
}
