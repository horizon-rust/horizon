use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// Name tag visibility, optional replacement text, faded alpha override, and exact lighting.
    /// API 372.
    pub(in crate::game) fn native_render_name_tag(
        &self,
        call: mod_api::__private::RenderNameTagCall<'_>,
    ) {
        self.fire_render_name_tag(call);
    }
}

#[cfg(test)]
mod render_name_tag_tests {
    use mod_api::{ClientHost, Hooks, ModEntry, RenderNameTagEvent};
    use mod_platform::testing::with_mods;

    struct CustomTag;
    #[mod_api::__subscriptions]
    impl Hooks for CustomTag {
        fn render_name_tag(&self, _: &dyn ClientHost, event: &mut RenderNameTagEvent<'_>) {
            assert_eq!(*event.faded_alpha, None);
            assert!(!event.exact_light);
            if event.entity_id == 42 {
                *event.faded_alpha = Some(0x33);
                event.exact_light = true;
            }
        }
    }

    #[test]
    fn render_name_tag_hook_propagates_faded_alpha_and_exact_light() {
        let mods: mod_api::Mods = vec![ModEntry::new("custom-tag", Box::new(CustomTag))].into();
        with_mods(mods, || {
            let host = mod_api::testing::FakeHost::default();
            let mut visible = true;
            let mut text = None;
            let mut faded_alpha = None;
            let mut exact_light = false;
            mod_api::dispatch_render_name_tag(
                &host,
                mod_api::__private::RenderNameTagCall {
                    entity_id: 42,
                    kind: "minecraft:cow",
                    vanilla_visible: true,
                    visible: &mut visible,
                    text: &mut text,
                    faded_alpha: &mut faded_alpha,
                    exact_light: &mut exact_light,
                },
            );
            assert_eq!(faded_alpha, Some(0x33));
            assert!(exact_light);

            // Leaving the new fields untouched preserves defaults.
            let mut faded_default = None;
            let mut exact_default = false;
            mod_api::dispatch_render_name_tag(
                &host,
                mod_api::__private::RenderNameTagCall {
                    entity_id: 7,
                    kind: "minecraft:cow",
                    vanilla_visible: true,
                    visible: &mut visible,
                    text: &mut text,
                    faded_alpha: &mut faded_default,
                    exact_light: &mut exact_default,
                },
            );
            assert_eq!(faded_default, None);
            assert!(!exact_default);
        });
    }
}
