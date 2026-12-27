use super::*;

#[test]
fn rebuilds_are_throttled_and_follow_the_camera() {
    let start = Instant::now();
    let eye = [0.0, 64.0, 0.0];
    assert!(needs_rebuild(None, false, start, eye));
    let built = Some((start, eye));
    let soon = start + Duration::from_millis(50);
    assert!(!needs_rebuild(built, true, soon, eye));
    let later = start + Duration::from_millis(300);
    assert!(needs_rebuild(built, true, later, eye));
    assert!(!needs_rebuild(built, false, later, [5.0, 64.0, 5.0]));
    assert!(needs_rebuild(built, false, later, [40.0, 64.0, 0.0]));
}

#[test]
fn the_nearest_reader_within_reach_is_chosen() {
    let centre = [0.5, 64.5, 0.5];
    let readers = [[2.5, 64.5, 0.5], [1.5, 64.5, 0.5], [0.5, 64.5, 10.0]];
    assert_eq!(nearest_reader(centre, readers), Some([1.5, 64.5, 0.5]));
    assert_eq!(nearest_reader(centre, [[0.5, 64.5, 10.0]]), None);
    assert_eq!(nearest_reader(centre, []), None);
}

#[test]
fn models_are_only_pushed_close_to_the_camera() {
    assert!(near([0, 64, 0], [0.5, 64.5, 0.5]));
    assert!(!near([0, 64, 0], [0.5, 64.5, MODEL_RANGE + 2.0]));
}
