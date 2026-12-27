//! Validation of proposed rename targets.

use crate::lsp_live::LspLiveError;

/// Validates a rename name before launching or querying a server.
pub fn validate_new_name(name: &str) -> Result<(), LspLiveError> {
    if name.is_empty() || name.len() > 256 || name.chars().any(is_hidden_character) {
        return Err(LspLiveError::InvalidNewName);
    }
    Ok(())
}

/// Control characters plus invisible format characters (bidi overrides, zero-width marks)
/// that would make a proposed name render differently from its bytes.
fn is_hidden_character(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{00AD}'
                | '\u{061C}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}'
                | '\u{FEFF}'
        )
}

#[cfg(test)]
mod tests {
    use super::validate_new_name;

    #[test]
    fn rejects_empty_oversized_control_and_invisible_names() {
        assert!(validate_new_name("renamed_value").is_ok());
        assert!(validate_new_name("ñandú").is_ok());
        for name in [
            String::new(),
            "a".repeat(257),
            "bad\nname".to_owned(),
            "evil\u{202E}name".to_owned(),
            "zero\u{200B}width".to_owned(),
            "\u{FEFF}bom".to_owned(),
        ] {
            assert!(validate_new_name(&name).is_err(), "{name:?}");
        }
    }
}
