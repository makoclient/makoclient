pub const AUTO_TEXT_SLOTS: usize = 8;
pub const MAX_AUTO_TEXT_CHARS: usize = 100;
pub const AUTO_TEXT_KEYS: [&str; AUTO_TEXT_SLOTS] = [
    "key_1", "key_2", "key_3", "key_4", "key_5", "key_6", "key_7", "key_8",
];

pub fn auto_text_slot(key: &str) -> Option<usize> {
    AUTO_TEXT_KEYS.iter().position(|known| *known == key)
}

pub(crate) fn clean_auto_text(text: &str) -> String {
    let mut units = 0;
    text.trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '§')
        .take_while(|c| {
            units += c.len_utf16();
            units <= MAX_AUTO_TEXT_CHARS
        })
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_one_sendable_chat_line() {
        assert_eq!(clean_auto_text("  /spawn \n"), "/spawn");
        assert_eq!(clean_auto_text("a\nb§cc\u{7f}"), "abcc");
        assert_eq!(clean_auto_text(&"x".repeat(300)).len(), 100);
        let emoji = clean_auto_text(&"\u{1f600}".repeat(80));
        assert_eq!(emoji.encode_utf16().count(), MAX_AUTO_TEXT_CHARS);
    }
}
