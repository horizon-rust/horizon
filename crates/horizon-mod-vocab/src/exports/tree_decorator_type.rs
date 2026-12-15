pub use world::tree_decorator_type::{TreeDecoratorContext, TreeDecoratorType};
mod __private {
    /// The tree decorator types the mods registered, for the executable to hand to the engine
    /// before any world opens. The config is decoded with `decode_feature_config`.
    pub use crate::world::tree_decorator_type::{
        TreeDecoratorTypeDeclaration, tree_decorator_type_declarations,
    };
}
