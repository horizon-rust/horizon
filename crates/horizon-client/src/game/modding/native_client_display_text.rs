//! The text of a text display a client sees (`ClientHost::client_display_text`): read from the
//! entity data the server sent this client, the same data the display is drawn from.
use super::{Game, api_values::TryIntoApi};
use horizon_client::{
    scoreboard::{comp_text, tag_to_json},
    text::Text as EngineText,
};
use horizon_protocol::entity_data::Value;
use mod_api::{EntityRef, Text};

/// `TextDisplay.DATA_TEXT_ID`.
const DATA_TEXT: u8 = 23;

/// The text a text display's entity data holds: the entry the server sent, else the default,
/// empty text (`SynchedEntityData.getNonDefaultValues` leaves a default entry out). `None` for
/// another kind of entity.
fn text_display_text(kind: &str, data: Option<&[(u8, i32, Value)]>) -> Option<EngineText> {
    if kind != "minecraft:text_display" {
        return None;
    }
    let sent = data.into_iter().flatten().find_map(|(index, _, value)| match value {
        Value::Text(tag) if *index == DATA_TEXT => Some(comp_text(&tag_to_json(tag))),
        _ => None,
    });
    Some(sent.unwrap_or_else(EngineText::empty))
}

impl Game<'_> {
    /// `TextDisplay.getText` as this client holds it; `None` for a stale handle, an entity this
    /// client is not shown, or another kind of entity. A text too deep for the API reads as its
    /// plain words.
    pub(super) fn client_display_text(&self, entity: EntityRef) -> Option<Text> {
        let (kind, _) = self.native_client_tracked(entity)?;
        let id = super::entity_id_to_wire(entity.id());
        let data = self.remote.as_ref()?.entity_mirror.data(id);
        let text = text_display_text(kind, data)?;
        Some(
            text.try_into_api()
                .unwrap_or_else(|_| Text::literal(text.plain())),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_display_reads_the_text_the_server_sent() {
        let data = [
            (8, 1, Value::Int(0)),
            (
                23,
                5,
                Value::Text(horizon_core::nbt::Tag::String("Boss: 42".into())),
            ),
        ];
        let text = text_display_text("minecraft:text_display", Some(&data)).unwrap();
        assert_eq!(text.plain(), "Boss: 42");
    }

    #[test]
    fn a_text_display_with_no_text_sent_reads_empty() {
        let text = text_display_text("minecraft:text_display", None).unwrap();
        assert_eq!(text.plain(), "");
    }

    #[test]
    fn another_kind_of_entity_has_no_display_text() {
        let data = [(23, 5, Value::Text(horizon_core::nbt::Tag::String("x".into())))];
        assert!(text_display_text("minecraft:item_display", Some(&data)).is_none());
        assert!(text_display_text("minecraft:armor_stand", None).is_none());
    }
}
