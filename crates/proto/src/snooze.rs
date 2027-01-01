//! The choices the snooze menu offers, besides a date of one's own.

use serde::{Deserialize, Serialize};

pub const MAX_SNOOZE_PRESETS: usize = 12;
/// A year.
pub const MAX_SNOOZE_MINUTES: u32 = 365 * 24 * 60;

const DAY_MINUTES: u16 = 24 * 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnoozeDay {
    /// Left out of the menu once the hour has passed.
    Today,
    Tomorrow,
    /// A weekday is always the next one after today.
    Monday,
    Tuesday,
    Wednesday,
    Thursday,
    Friday,
    Saturday,
    Sunday,
}

impl SnoozeDay {
    pub const ALL: [Self; 9] = [
        Self::Today,
        Self::Tomorrow,
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
        Self::Sunday,
    ];

    /// How many days from today it is, when today is `weekday` (0 is Sunday).
    pub fn days_from(self, weekday: u32) -> u32 {
        let wanted = match self {
            Self::Today => return 0,
            Self::Tomorrow => return 1,
            Self::Sunday => 0,
            Self::Monday => 1,
            Self::Tuesday => 2,
            Self::Wednesday => 3,
            Self::Thursday => 4,
            Self::Friday => 5,
            Self::Saturday => 6,
        };
        match (wanted + 7 - weekday % 7) % 7 {
            0 => 7,
            days => days,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SnoozePreset {
    /// For so long from now.
    After { minutes: u32 },
    /// Until a time of this device's clock, counted in minutes from midnight.
    At { day: SnoozeDay, minute: u16 },
}

impl SnoozePreset {
    pub fn is_valid(self) -> bool {
        match self {
            Self::After { minutes } => (1..=MAX_SNOOZE_MINUTES).contains(&minutes),
            Self::At { minute, .. } => minute < DAY_MINUTES,
        }
    }

    pub fn defaults() -> Vec<Self> {
        let at = |day, hour: u16| Self::At {
            day,
            minute: hour * 60,
        };
        vec![
            Self::After { minutes: 60 },
            Self::After { minutes: 180 },
            at(SnoozeDay::Tomorrow, 9),
            at(SnoozeDay::Monday, 9),
            at(SnoozeDay::Today, 18),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_weekday_is_the_next_one() {
        assert_eq!(SnoozeDay::Today.days_from(3), 0);
        assert_eq!(SnoozeDay::Tomorrow.days_from(6), 1);
        assert_eq!(SnoozeDay::Monday.days_from(1), 7);
        assert_eq!(SnoozeDay::Monday.days_from(0), 1);
        assert_eq!(SnoozeDay::Sunday.days_from(0), 7);
        assert_eq!(SnoozeDay::Sunday.days_from(6), 1);
        assert_eq!(SnoozeDay::Saturday.days_from(0), 6);
    }

    #[test]
    fn the_limits_are_included() {
        let after = |minutes| SnoozePreset::After { minutes }.is_valid();
        assert!(!after(0) && after(1) && after(MAX_SNOOZE_MINUTES));
        assert!(!after(MAX_SNOOZE_MINUTES + 1));
        let at = |minute| SnoozePreset::At {
            day: SnoozeDay::Today,
            minute,
        };
        assert!(at(0).is_valid() && at(1439).is_valid() && !at(1440).is_valid());
        assert!(
            SnoozePreset::defaults()
                .into_iter()
                .all(SnoozePreset::is_valid)
        );
    }

    #[test]
    fn older_settings_get_the_usual_choices() {
        let settings: crate::Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.snooze_presets, SnoozePreset::defaults());
        let none: crate::Settings = serde_json::from_str(r#"{"snooze_presets":[]}"#).unwrap();
        assert!(none.snooze_presets.is_empty());
    }
}
