use super::harness::replay_after;

const STATES: &str = "1.21.11-command-states/answers.json";

/// Run 53166328107 (`1.21.11-command-states`), on its floor of stone.
fn states_answer(scenes: &[(&str, usize)]) {
    for (scene, count) in scenes {
        let floor = ["fill 0 3 0 8 3 8 stone"];
        assert_eq!(replay_after(&floor, STATES, scene), *count, "{scene}");
    }
}

#[test]
fn a_placed_block_needs_only_the_properties_that_differ() {
    states_answer(&[("place", 31), ("fill", 13)]);
}

#[test]
fn a_filter_means_any_value_of_a_property_it_leaves_out() {
    states_answer(&[("filter", 33)]);
}

#[test]
fn a_wrong_block_state_is_marked_where_it_is_wrong() {
    states_answer(&[("place_errors_1", 24), ("place_errors_2", 23)]);
}

#[test]
fn a_wrong_filter_is_marked_where_it_is_wrong() {
    states_answer(&[("filter_errors_1", 24), ("filter_errors_2", 20)]);
}

#[test]
fn block_states_may_be_quoted_and_padded() {
    states_answer(&[
        ("place_more_1", 24),
        ("place_more_2", 18),
        ("filter_more", 14),
    ]);
}
