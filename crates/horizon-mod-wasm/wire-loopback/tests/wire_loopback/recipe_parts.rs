//! A part of a recipe list crosses the host boundary whole, and its arguments in order.
use super::*;
struct World;
impl mod_api::Host for World {}
mod_api::impl_host_areas!(World, except(recipes));
impl mod_api::prelude::RecipesHost for World {
    fn recipes_of_type_part(&self, kind: &str, start: u32, max: u32) -> mod_api::RecipePart {
        assert_eq!((kind, start, max), ("minecraft:crafting", 256, 64));
        let mut recipe = mod_api::Recipe::new(
            "test:recipe",
            kind,
            std::sync::Arc::new(serde_json::json!({"source": "test"})),
        );
        recipe.ingredients = vec![mod_api::Ingredient::of(vec![
            "test:second".into(),
            "test:first".into(),
        ])];
        mod_api::RecipePart::new(vec![recipe], Some(320), 18_000, u64::MAX)
    }
}
#[test]
fn a_recipe_part_crosses_the_host_wire() {
    mod_api::__private::initialize().unwrap();
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let world = World;
    let mut frame = boundary::Frame::default();
    frame.set_host(&world);
    let mut cx = boundary::Cx::default();
    cx.frames.push(frame);
    let id = boundary::import_id("Host", "recipes_of_type_part").unwrap();
    let mut input = Writer::new();
    input.put("minecraft:crafting");
    input.put(&256u32);
    input.put(&64u32);
    let mut output = Writer::new();
    unsafe { boundary::serve(id, &mut cx, input.bytes(), &mut output) }.unwrap();
    let part = Reader::decode::<mod_api::RecipePart>(output.bytes()).unwrap();
    assert_eq!(
        (part.next, part.total, part.revision),
        (Some(320), 18_000, u64::MAX)
    );
    assert_eq!(part.recipes.len(), 1);
    assert_eq!(part.recipes[0].id, "test:recipe");
    assert_eq!(
        part.recipes[0].ingredients[0].order,
        ["test:second", "test:first"]
    );
    assert_eq!(part.recipes[0].json["source"], "test");
}
