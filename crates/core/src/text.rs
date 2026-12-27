/// Whether terminal output replaces the character with a `\u{..}` escape.
///
/// Covers control characters and invisible formatting characters that can reorder or hide text.
pub fn needs_terminal_escape(character: char) -> bool {
    character.is_control()
        || matches!(
            character, '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}'
        )
}
