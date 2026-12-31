//! When TDLib may delete downloaded files on its own: the "Keep media" and
//! "Maximum cache size" settings turned into the options of its storage
//! optimizer, for every account, at every start.
//!
//! TDLib's optimizer is off unless asked for. Once on, it runs about daily
//! and applies **all** of its limits, each with a default of its own:
//! unused for 23 hours, 100 MiB in total, 40 000 files. So turning it on for
//! one limit silently brings the others, and files the user wanted kept are
//! downloaded again. Every limit is therefore set explicitly here, to the
//! user's choice or to "never".
//!
//! Nothing here deletes anything by itself, and nothing but downloaded files
//! is ever in question: the optimizer does not touch the database.

use gtk::gio;
use gtk::prelude::*;
use tdlib::enums::OptionValue;

use crate::utils;

/// The largest value TDLib accepts for these options.
const NO_LIMIT: i64 = i32::MAX as i64;

const KEEP_MEDIA_KEY: &str = "keep-media-days";
const MAX_SIZE_KEY: &str = "max-cache-size-mib";

/// The two settings; 0 is "forever" and "unlimited".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StoragePolicy {
    pub(crate) keep_days: i32,
    pub(crate) max_size_mib: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PolicyValue {
    Boolean(bool),
    Integer(i64),
}

impl StoragePolicy {
    pub(crate) fn from_settings(settings: &gio::Settings) -> Self {
        Self {
            keep_days: settings.int(KEEP_MEDIA_KEY),
            max_size_mib: settings.int(MAX_SIZE_KEY),
        }
    }

    /// Whether TDLib deletes anything by itself.
    pub(crate) fn optimizer_enabled(&self) -> bool {
        self.keep_days > 0 || self.max_size_mib > 0
    }

    /// The options to set, in an order that never leaves the optimizer on
    /// with a limit the user did not choose: the limits first when it is
    /// being turned on, the switch first when it is being turned off.
    pub(crate) fn options(&self) -> Vec<(&'static str, PolicyValue)> {
        let seconds = match self.keep_days {
            days if days > 0 => (i64::from(days) * 24 * 60 * 60).min(NO_LIMIT),
            _ => NO_LIMIT,
        };
        // TDLib counts this one in KiB.
        let kib = match self.max_size_mib {
            mib if mib > 0 => (i64::from(mib) * 1024).min(NO_LIMIT),
            _ => NO_LIMIT,
        };
        let switch = (
            "use_storage_optimizer",
            PolicyValue::Boolean(self.optimizer_enabled()),
        );
        let mut options = vec![
            (
                "storage_max_time_from_last_access",
                PolicyValue::Integer(seconds),
            ),
            ("storage_max_files_size", PolicyValue::Integer(kib)),
            // There is no setting for a number of files: never a reason to
            // delete one.
            ("storage_max_file_count", PolicyValue::Integer(NO_LIMIT)),
        ];
        if self.optimizer_enabled() {
            options.push(switch);
        } else {
            options.insert(0, switch);
        }
        options
    }

    /// Sets the options on one account.
    pub(crate) async fn apply(&self, client_id: i32) {
        for (name, value) in self.options() {
            let value = match value {
                PolicyValue::Boolean(value) => {
                    OptionValue::Boolean(tdlib::types::OptionValueBoolean { value })
                }
                PolicyValue::Integer(value) => {
                    OptionValue::Integer(tdlib::types::OptionValueInteger { value })
                }
            };
            if let Err(e) = tdlib::functions::set_option(name.to_string(), Some(value), client_id).await
            {
                log::warn!("Failed to set the storage option {name}: {}", e.message);
                // Without all the limits in place the optimizer must not run.
                if name != "use_storage_optimizer" {
                    let _ = tdlib::functions::set_option(
                        "use_storage_optimizer".to_string(),
                        Some(OptionValue::Boolean(tdlib::types::OptionValueBoolean {
                            value: false,
                        })),
                        client_id,
                    )
                    .await;
                }
                return;
            }
        }
    }
}

/// Applies the stored policy to the account now and again whenever either
/// setting changes, for as long as the returned settings object is kept.
pub(crate) fn follow(client_id: i32) -> gio::Settings {
    let settings = gio::Settings::new(crate::config::APP_ID);
    let apply = move |settings: &gio::Settings| {
        let policy = StoragePolicy::from_settings(settings);
        utils::spawn(async move { policy.apply(client_id).await });
    };
    apply(&settings);
    for key in [KEEP_MEDIA_KEY, MAX_SIZE_KEY] {
        settings.connect_changed(Some(key), move |settings, _| apply(settings));
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(policy: StoragePolicy, name: &str) -> PolicyValue {
        policy
            .options()
            .into_iter()
            .find(|(option, _)| *option == name)
            .unwrap()
            .1
    }

    #[test]
    fn forever_and_unlimited_never_delete() {
        let policy = StoragePolicy {
            keep_days: 0,
            max_size_mib: 0,
        };
        assert!(!policy.optimizer_enabled());
        let options = policy.options();
        // Off before anything else is touched.
        assert_eq!(
            options[0],
            ("use_storage_optimizer", PolicyValue::Boolean(false))
        );
        // And should something else turn it on, no default limit applies.
        for name in [
            "storage_max_time_from_last_access",
            "storage_max_files_size",
            "storage_max_file_count",
        ] {
            assert_eq!(value(policy, name), PolicyValue::Integer(NO_LIMIT));
        }
    }

    #[test]
    fn a_period_alone_brings_no_size_or_count_limit() {
        let policy = StoragePolicy {
            keep_days: 30,
            max_size_mib: 0,
        };
        assert!(policy.optimizer_enabled());
        assert_eq!(
            value(policy, "storage_max_time_from_last_access"),
            PolicyValue::Integer(30 * 24 * 60 * 60)
        );
        assert_eq!(
            value(policy, "storage_max_files_size"),
            PolicyValue::Integer(NO_LIMIT)
        );
        assert_eq!(
            value(policy, "storage_max_file_count"),
            PolicyValue::Integer(NO_LIMIT)
        );
        // On only after every limit is in place.
        assert_eq!(
            policy.options().last(),
            Some(&("use_storage_optimizer", PolicyValue::Boolean(true)))
        );
    }

    #[test]
    fn a_size_alone_keeps_files_of_any_age() {
        let policy = StoragePolicy {
            keep_days: 0,
            max_size_mib: 5 * 1024,
        };
        assert!(policy.optimizer_enabled());
        assert_eq!(
            value(policy, "storage_max_files_size"),
            PolicyValue::Integer(5 * 1024 * 1024)
        );
        assert_eq!(
            value(policy, "storage_max_time_from_last_access"),
            PolicyValue::Integer(NO_LIMIT)
        );
    }

    #[test]
    fn values_stay_in_the_range_tdlib_accepts() {
        let policy = StoragePolicy {
            keep_days: 3650,
            max_size_mib: 1_048_576,
        };
        for (_, value) in policy.options() {
            if let PolicyValue::Integer(value) = value {
                assert!((0..=NO_LIMIT).contains(&value));
            }
        }
    }
}
