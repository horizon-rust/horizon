use horizon_client_render::render_slots::upscale::{self, NativeUpscale};

#[test]
fn upscale_slot_is_optional_and_installed_once() {
    assert!(!upscale::is_installed());

    fn first_listener(frame: &mut NativeUpscale<'_>) {
        frame.mark_handled();
    }

    fn second_listener(_frame: &mut NativeUpscale<'_>) {
        panic!("second upscale selector replaced the first");
    }

    upscale::install(|| Some(first_listener));
    assert!(upscale::is_installed());

    upscale::install(|| Some(second_listener));
    assert!(upscale::is_installed());
}
