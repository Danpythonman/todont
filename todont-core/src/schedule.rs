//! When to notify about a task: the reminder/nag rules shared by the
//! server's ntfy notifier and the Android app's local alarms.
//!
//! - **Reminder:** one notification when a task comes due, or its lead
//!   time before. Moving the due date earns a fresh reminder.
//! - **Nag:** repeats every nag interval while an overdue task stays open,
//!   timed from the last notification. With reminders off, the first nag
//!   comes one interval after the due time.
//!
//! Everything here is pure: callers supply the task's settings, what they
//! last sent for it, and the time.

use crate::alerts::{Nag, Remind};

/// The defaults for tasks whose remind/nag is "default".
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
pub struct Defaults {
    /// Minutes before the due time to remind; 0 is "at the due time".
    pub lead_minutes: u32,
    /// Minutes between nags; 0 turns nags off.
    pub nag_minutes: u32,
}

impl Default for Defaults {
    /// The same defaults as the server's `[ntfy]` config.
    fn default() -> Self {
        Defaults {
            lead_minutes: 0,
            nag_minutes: 120,
        }
    }
}

/// What was last sent for a task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sent {
    /// The due time it was sent for (unix seconds).
    pub due: i64,
    /// When it was sent (unix seconds).
    pub at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// First notification for this due time.
    Reminder,
    /// Still not done, and the nag interval passed since the last one.
    Nag,
}

/// An open task's alert settings, plus what was last sent for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Alerts {
    /// Unix seconds.
    pub due: i64,
    pub remind: Remind,
    pub nag: Nag,
    pub sent: Option<Sent>,
}

impl Alerts {
    /// The next notification and when it becomes due (unix seconds), or
    /// `None` if there will be none. The time may already have passed: a
    /// notification is due whenever `now >= at`.
    pub fn next(&self, defaults: Defaults) -> Option<(i64, Kind)> {
        // Whatever was sent for an earlier due time no longer counts.
        let sent = self.sent.filter(|s| s.due == self.due);
        if sent.is_none()
            && let Some(lead) = self.remind.resolve(defaults.lead_minutes)
        {
            // New task, or its due date moved: remind about the new time.
            return Some((self.due - 60 * i64::from(lead), Kind::Reminder));
        }
        let every = 60 * i64::from(self.nag.resolve(defaults.nag_minutes)?);
        // Timed from the last notification; with reminders off, from the
        // due time. Never before the task is actually overdue.
        let since = sent.map_or(self.due, |s| s.at);
        Some(((since + every).max(self.due), Kind::Nag))
    }

    /// What to send at `now`, if anything.
    pub fn due_now(&self, now: i64, defaults: Defaults) -> Option<Kind> {
        self.next(defaults)
            .and_then(|(at, kind)| (now >= at).then_some(kind))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOUR: i64 = 3_600;
    const T0: i64 = 1_790_000_000;

    fn alerts(remind: Remind, nag: Nag, sent: Option<(i64, i64)>) -> Alerts {
        Alerts {
            due: T0,
            remind,
            nag,
            sent: sent.map(|(due, at)| Sent { due, at }),
        }
    }

    const D: Defaults = Defaults {
        lead_minutes: 0,
        nag_minutes: 120,
    };

    #[test]
    fn reminder_then_nags_from_the_last_one() {
        let a = alerts(Remind::Default, Nag::Default, None);
        assert_eq!(a.next(D), Some((T0, Kind::Reminder)));
        assert_eq!(a.due_now(T0 - 1, D), None);
        assert_eq!(a.due_now(T0, D), Some(Kind::Reminder));

        // Reminded 5 minutes late: the nag is timed from then.
        let a = alerts(Remind::Default, Nag::Default, Some((T0, T0 + 300)));
        assert_eq!(a.next(D), Some((T0 + 300 + 2 * HOUR, Kind::Nag)));
    }

    #[test]
    fn lead_time_and_moved_due_dates() {
        let a = alerts(Remind::Before(15), Nag::Off, None);
        assert_eq!(a.next(D), Some((T0 - 15 * 60, Kind::Reminder)));
        // Sent for an older due time: remind again for this one.
        let a = alerts(Remind::Before(15), Nag::Off, Some((T0 - HOUR, T0)));
        assert_eq!(a.next(D), Some((T0 - 15 * 60, Kind::Reminder)));
        // Sent for this one, nags off: nothing more.
        let a = alerts(Remind::Before(15), Nag::Off, Some((T0, T0 - 900)));
        assert_eq!(a.next(D), None);
    }

    #[test]
    fn early_reminder_still_waits_for_overdue_to_nag() {
        // Reminded a day early with 30-minute nags: the first nag comes at
        // the due time, not 30 minutes after the reminder.
        let a = alerts(
            Remind::Before(24 * 60),
            Nag::Every(30),
            Some((T0, T0 - 24 * HOUR)),
        );
        assert_eq!(a.next(D), Some((T0, Kind::Nag)));
    }

    #[test]
    fn reminders_off_nags_one_interval_late() {
        let a = alerts(Remind::Off, Nag::Every(30), None);
        assert_eq!(a.next(D), Some((T0 + 30 * 60, Kind::Nag)));
        let a = alerts(Remind::Off, Nag::Off, None);
        assert_eq!(a.next(D), None);
    }

    #[test]
    fn defaults_apply_and_zero_nag_means_off() {
        let d = Defaults {
            lead_minutes: 10,
            nag_minutes: 0,
        };
        let a = alerts(Remind::Default, Nag::Default, None);
        assert_eq!(a.next(d), Some((T0 - 600, Kind::Reminder)));
        let a = alerts(Remind::Default, Nag::Default, Some((T0, T0 - 600)));
        assert_eq!(a.next(d), None);
    }
}
