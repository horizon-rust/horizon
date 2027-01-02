use super::*;

impl Launcher {
    // ----- The Create dialog ----------------------------------------------------------------

    pub(crate) fn create_dialog(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.glass_create_dialog(cx)
    }
}
