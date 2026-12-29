//! The values of TDLib options, as delivered by `updateOption`.
//!
//! TDLib announces every option once after start and again whenever it
//! changes, so the store is always complete for the options TDLib knows.

use std::collections::HashMap;

use tdlib::enums::OptionValue;

/// A typed option value; `optionValueEmpty` removes the option instead.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StoredOption {
    Boolean(bool),
    Integer(i64),
    String(String),
}

#[derive(Debug, Default)]
pub(crate) struct OptionStore(HashMap<String, StoredOption>);

impl OptionStore {
    /// Applies an `updateOption`. Returns whether the stored value changed.
    pub(crate) fn apply(&mut self, name: &str, value: OptionValue) -> bool {
        let value = match value {
            OptionValue::Boolean(data) => Some(StoredOption::Boolean(data.value)),
            OptionValue::Integer(data) => Some(StoredOption::Integer(data.value)),
            OptionValue::String(data) => Some(StoredOption::String(data.value)),
            // An unknown option, or one back at its default value.
            OptionValue::Empty => None,
        };
        match value {
            Some(value) => {
                if self.0.get(name) == Some(&value) {
                    return false;
                }
                self.0.insert(name.to_owned(), value);
                true
            }
            None => self.0.remove(name).is_some(),
        }
    }

    pub(crate) fn i64(&self, name: &str) -> Option<i64> {
        match self.0.get(name)? {
            StoredOption::Integer(value) => Some(*value),
            // TDLib sends some numeric options as strings when they do not
            // fit a JSON number.
            StoredOption::String(value) => value.parse().ok(),
            StoredOption::Boolean(_) => None,
        }
    }

    pub(crate) fn string(&self, name: &str) -> Option<String> {
        match self.0.get(name)? {
            StoredOption::String(value) => Some(value.clone()),
            StoredOption::Integer(_) | StoredOption::Boolean(_) => None,
        }
    }

    pub(crate) fn bool(&self, name: &str) -> Option<bool> {
        match self.0.get(name)? {
            StoredOption::Boolean(value) => Some(*value),
            StoredOption::Integer(_) | StoredOption::String(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use tdlib::types::OptionValueBoolean;
    use tdlib::types::OptionValueInteger;
    use tdlib::types::OptionValueString;

    use super::*;

    fn integer(value: i64) -> OptionValue {
        OptionValue::Integer(OptionValueInteger { value })
    }

    fn string(value: &str) -> OptionValue {
        OptionValue::String(OptionValueString {
            value: value.to_owned(),
        })
    }

    fn boolean(value: bool) -> OptionValue {
        OptionValue::Boolean(OptionValueBoolean { value })
    }

    #[test]
    fn stores_typed_values() {
        let mut store = OptionStore::default();
        assert!(store.apply("message_text_length_max", integer(4096)));
        assert!(store.apply("version", string("1.8.66")));
        assert!(store.apply("is_premium", boolean(true)));

        assert_eq!(store.i64("message_text_length_max"), Some(4096));
        assert_eq!(store.string("version").as_deref(), Some("1.8.66"));
        assert_eq!(store.bool("is_premium"), Some(true));
    }

    #[test]
    fn wrong_type_reads_as_none() {
        let mut store = OptionStore::default();
        store.apply("is_premium", boolean(true));
        store.apply("pinned_chat_count_max", integer(5));

        assert_eq!(store.i64("is_premium"), None);
        assert_eq!(store.string("pinned_chat_count_max"), None);
        assert_eq!(store.bool("pinned_chat_count_max"), None);
        assert_eq!(store.i64("unknown"), None);
    }

    #[test]
    fn numeric_string_reads_as_integer() {
        let mut store = OptionStore::default();
        store.apply("my_id", string("123456789012"));
        assert_eq!(store.i64("my_id"), Some(123_456_789_012));
        store.apply("version", string("1.8.66"));
        assert_eq!(store.i64("version"), None);
    }

    #[test]
    fn reports_only_real_changes() {
        let mut store = OptionStore::default();
        assert!(store.apply("chat_folder_count_max", integer(10)));
        assert!(!store.apply("chat_folder_count_max", integer(10)));
        assert!(store.apply("chat_folder_count_max", integer(20)));
        assert_eq!(store.i64("chat_folder_count_max"), Some(20));
    }

    #[test]
    fn empty_value_removes_the_option() {
        let mut store = OptionStore::default();
        assert!(!store.apply("is_premium", OptionValue::Empty));
        store.apply("is_premium", boolean(true));
        assert!(store.apply("is_premium", OptionValue::Empty));
        assert_eq!(store.bool("is_premium"), None);
        assert!(!store.apply("is_premium", OptionValue::Empty));
    }
}
