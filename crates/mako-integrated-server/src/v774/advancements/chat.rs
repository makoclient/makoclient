//! The chat line for everybody when a player finishes an advancement.

use mako_protocol::v774::nbt::Nbt;
use mako_protocol::v774::screens::clientbound::{FRAME_CHALLENGE, FRAME_GOAL};

use super::super::commands::{compound, string};
use super::Advancements;

impl Advancements {
    /// The chat line when `player` finishes `id`; `None` when it has none.
    pub fn announcement(&self, id: &str, player: Nbt) -> Option<Nbt> {
        let entry = self.entry(id).filter(|entry| entry.announced)?;
        let display = entry.wire.display.as_ref()?;
        let (key, color) = match display.frame {
            FRAME_CHALLENGE => ("chat.type.advancement.challenge", "dark_purple"),
            FRAME_GOAL => ("chat.type.advancement.goal", "green"),
            _ => ("chat.type.advancement.task", "green"),
        };
        // All entries of an NBT list are of one kind.
        let line_break = match &display.description {
            Nbt::Compound(_) => compound(vec![("", string("\n"))]),
            _ => string("\n"),
        };
        let about = vec![line_break, display.description.clone()];
        let hover = styled(
            &display.title,
            vec![("color", string(color)), ("extra", Nbt::List(about))],
        );
        let hover = compound(vec![("action", string("show_text")), ("value", hover)]);
        let title = styled(&display.title, vec![("hover_event", hover)]);
        let title = compound(vec![
            ("translate", string("chat.square_brackets")),
            ("color", string(color)),
            ("with", Nbt::List(vec![title])),
        ]);
        Some(compound(vec![
            ("translate", string(key)),
            ("with", Nbt::List(vec![player, title])),
        ]))
    }
}

fn styled(text: &Nbt, more: Vec<(&str, Nbt)>) -> Nbt {
    let mut fields = match text {
        Nbt::Compound(fields) => fields.clone(),
        text => vec![("text".into(), text.clone())],
    };
    fields.retain(|(name, _)| more.iter().all(|(other, _)| *other != name.as_str()));
    fields.extend(more.into_iter().map(|(name, value)| (name.into(), value)));
    Nbt::Compound(fields)
}

#[cfg(test)]
mod tests {
    use mako_world_v774::ItemRegistry;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_challenge_has_its_own_line_and_colour() {
        let items = ItemRegistry::from_items_report(br#"{"minecraft:stone": {}}"#).unwrap();
        let line = |more: serde_json::Value| {
            let mut display = json!({
                "icon": {"id": "minecraft:stone"},
                "title": {"translate": "t"},
                "description": {"translate": "d"}
            });
            let more = more.as_object().unwrap().clone();
            display.as_object_mut().unwrap().extend(more);
            let criteria = json!({"c": {"trigger": "minecraft:impossible"}});
            let file = json!({"criteria": criteria, "display": display});
            let files = [("a:b".to_owned(), file.to_string().into_bytes())];
            let all = Advancements::read(&files, &items, &mut |_| None);
            all.announcement("a:b", string("Somebody"))
        };
        let challenge = line(json!({"frame": "challenge"})).unwrap();
        let text = |nbt: Option<&Nbt>| nbt.and_then(Nbt::as_str).map(str::to_owned);
        let key = text(challenge.get("translate")).unwrap();
        assert_eq!(key, "chat.type.advancement.challenge");
        let Some(Nbt::List(with)) = challenge.get("with") else {
            panic!("{challenge:?}");
        };
        assert_eq!(with[0], string("Somebody"));
        assert_eq!(text(with[1].get("color")).unwrap(), "dark_purple");
        assert!(line(json!({"announce_to_chat": false})).is_none());
    }
}
