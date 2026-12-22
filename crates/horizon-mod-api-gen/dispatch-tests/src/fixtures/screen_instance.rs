mod api {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum ScreenInstancePhase {
        Initialized,
        Removed,
    }
}
