//! What an older client is told a stand-in item is, and the way back. A stack of an item the client's release
//! lacks reaches it as a similar item ([`super::ids::Substitutes`]) under the real item's name, marked in its
//! custom data; a creative client that hands the stack back ([`restore`]) gives the server the real item again.
//! A translated text naming such an item or mob carries its English name as the fallback.

use std::{borrow::Cow, cell::Cell};

use horizon_core::nbt::{Compound, JavaString, Tag};

use super::{
    ids::{self, Way, down_or_substitute},
    pinned_ids::data_component_type::{CUSTOM_DATA, ITEM_NAME},
    v1_20_6_ids::LACKED_NAMES,
};
use crate::item::{Component, Stack};

/// The custom data key naming the item a stand-in stack stands for.
const MARKER: &str = "horizon:stand_in";

fn java(text: &str) -> JavaString {
    JavaString::from(text)
}

/// The name an older client reads: its own translation where it has one, else the English one.
fn name(key: &str, english: &str) -> Tag {
    let mut tag = Compound::default();
    tag.insert(java("translate"), Tag::String(java(key)));
    tag.insert(java("fallback"), Tag::String(java(english)));
    Tag::Compound(tag)
}

/// `stack` as it is written for the client: renamed and marked if its item goes out as a stand-in.
pub(crate) fn mark(stack: &Stack) -> Cow<'_, Stack> {
    let Some((ids, Way::Down)) = ids::active() else {
        return Cow::Borrowed(stack);
    };
    if ids.item.down(stack.item).is_some()
        || down_or_substitute(ids.item, ids.substitutes.item, stack.item).is_none()
    {
        return Cow::Borrowed(stack);
    }
    let Some(&(_, key, english)) = LACKED_NAMES.iter().find(|n| n.0 == stack.item) else {
        return Cow::Borrowed(stack);
    };
    let mut marked = stack.clone();
    let mut data = match marked.component(CUSTOM_DATA) {
        Some(Component::Nbt(Tag::Compound(data))) => data.clone(),
        _ => Compound::default(),
    };
    data.insert(java(MARKER), Tag::String(java(key)));
    marked.added.retain(|(kind, _)| *kind != CUSTOM_DATA);
    marked
        .added
        .push((CUSTOM_DATA, Component::Nbt(Tag::Compound(data))));
    if marked.component(ITEM_NAME).is_none() {
        marked
            .added
            .push((ITEM_NAME, Component::Text(name(key, english))));
    }
    marked
        .removed
        .retain(|kind| *kind != CUSTOM_DATA && *kind != ITEM_NAME);
    marked.wire = Default::default();
    Cow::Owned(marked)
}

thread_local! {
    static RESTORING: Cell<bool> = const { Cell::new(false) };
}

/// While this lives, every stack read on this thread, those inside a container or bundle included, is
/// [`restore`]d: for what a client sends.
pub(crate) struct Restoring(());

impl Restoring {
    pub(crate) fn start() -> Self {
        RESTORING.set(true);
        Self(())
    }
}

impl Drop for Restoring {
    fn drop(&mut self) {
        RESTORING.set(false);
    }
}

/// Gives a stack read from a client, while [`Restoring`], the item it stands for, without the mark and the
/// name [`mark`] added.
pub(crate) fn restore(stack: &mut Stack) {
    if !RESTORING.get() {
        return;
    }
    let Some(Component::Nbt(Tag::Compound(data))) = stack.component(CUSTOM_DATA) else {
        return;
    };
    let mut data = data.clone();
    let Some(Tag::String(key)) = data.remove(&java(MARKER)) else {
        return;
    };
    let Some(&(item, key, english)) = LACKED_NAMES.iter().find(|n| n.0 >= 0 && java(n.1) == key)
    else {
        return;
    };
    stack.item = item;
    let added_name = Component::Text(name(key, english));
    stack.added.retain(|(kind, value)| {
        *kind != CUSTOM_DATA && !(*kind == ITEM_NAME && *value == added_name)
    });
    if !data.is_empty() {
        stack
            .added
            .push((CUSTOM_DATA, Component::Nbt(Tag::Compound(data))));
    }
    stack.wire = Default::default();
}

/// Adds the English fallback to every translated text in `tag` that names an item or mob the client lacks.
pub(crate) fn text_fallbacks(tag: &mut Tag) {
    match tag {
        Tag::List(list) => list.iter_mut().for_each(text_fallbacks),
        Tag::Compound(text) => {
            if let Some(Tag::String(key)) = text.get(&java("translate"))
                && let Some(&(_, _, english)) = LACKED_NAMES.iter().find(|n| java(n.1) == *key)
            {
                text.entry(java("fallback"))
                    .or_insert_with(|| Tag::String(java(english)));
            }
            text.values_mut().for_each(text_fallbacks);
        }
        _ => {}
    }
}

#[cfg(test)]
#[path = "stand_in/tests.rs"]
mod tests;
