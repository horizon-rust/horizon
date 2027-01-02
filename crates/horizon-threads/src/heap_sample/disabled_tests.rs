use super::{Config, start};

#[test]
fn heap_sampling_is_disabled_when_another_allocator_is_selected() {
    assert!(
        start(Config {
            interval: 0,
            block_s: 5.0,
        })
        .is_none()
    );
    assert!(
        start(Config {
            interval: 512,
            block_s: 5.0,
        })
        .is_none()
    );
}
