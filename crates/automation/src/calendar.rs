//! Weekly profile windows, with an explicit UTC implementation. A named zone
//! with daylight-saving transitions is rejected until a timezone provider exists.
use burstpeer_protocol_v2::hash::sha256;
use std::collections::{BTreeSet, VecDeque};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CalendarError {
    InvalidWindow,
    DuplicateWindow,
    Capacity,
    UnsupportedTimeZone,
    ClockWentBackwards,
    StaleDecision,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WeeklyWindow {
    pub id: u128,
    /// Bit 0 Monday .. bit 6 Sunday.
    pub weekdays: u8,
    /// Half-open same-day interval; split an overnight interval into two windows.
    pub first_minute: u16,
    pub end_minute: u16,
    pub profile_id: u128,
    pub priority: u16,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileActivation {
    pub occurrence_id: u128,
    pub window_id: u128,
    pub profile_id: u128,
    pub day_since_epoch: u64,
}

pub struct WeeklyCalendar {
    revision: u64,
    windows: Vec<WeeklyWindow>,
    segments: [Vec<Segment>; 7],
    accepted: BTreeSet<u128>,
    history: VecDeque<u128>,
    maximum_history: usize,
    last_utc: Option<u64>,
}

struct Segment {
    first_minute: u16,
    end_minute: u16,
    window_index: Option<usize>,
}

impl WeeklyCalendar {
    pub fn new(
        timezone: &str,
        revision: u64,
        mut windows: Vec<WeeklyWindow>,
        maximum_history: usize,
    ) -> Result<Self, CalendarError> {
        if !matches!(timezone, "UTC" | "Etc/UTC") {
            return Err(CalendarError::UnsupportedTimeZone);
        }
        if windows.len() > 1024 || maximum_history == 0 || maximum_history > 100_000 {
            return Err(CalendarError::Capacity);
        }
        let mut ids = BTreeSet::new();
        for window in &windows {
            if window.weekdays == 0
                || window.weekdays & 0x80 != 0
                || window.first_minute >= window.end_minute
                || window.end_minute > 1440
            {
                return Err(CalendarError::InvalidWindow);
            }
            if !ids.insert(window.id) {
                return Err(CalendarError::DuplicateWindow);
            }
        }
        windows.sort_by(|a, b| b.priority.cmp(&a.priority).then(a.id.cmp(&b.id)));
        // Compile overlapping windows once. A lower-priority window re-entered
        // after an override gets a distinct occurrence, so its profile returns.
        let segments = std::array::from_fn(|weekday| {
            let mut boundaries: BTreeSet<u16> = [0, 1440].into_iter().collect();
            for window in &windows {
                if window.weekdays & (1 << weekday) != 0 {
                    boundaries.insert(window.first_minute);
                    boundaries.insert(window.end_minute);
                }
            }
            let boundaries: Vec<_> = boundaries.into_iter().collect();
            let mut segments: Vec<Segment> = Vec::new();
            for pair in boundaries.windows(2) {
                let active = windows.iter().position(|window| {
                    window.weekdays & (1 << weekday) != 0
                        && pair[0] >= window.first_minute
                        && pair[0] < window.end_minute
                });
                match segments.last_mut() {
                    Some(previous) if previous.window_index == active => {
                        previous.end_minute = pair[1];
                        continue;
                    }
                    _ => {}
                }
                segments.push(Segment {
                    first_minute: pair[0],
                    end_minute: pair[1],
                    window_index: active,
                });
            }
            segments
        });
        Ok(Self {
            revision,
            windows,
            segments,
            accepted: BTreeSet::new(),
            history: VecDeque::new(),
            maximum_history,
            last_utc: None,
        })
    }
    pub fn preview(
        &mut self,
        utc_unix_seconds: u64,
    ) -> Result<Option<ProfileActivation>, CalendarError> {
        if self.last_utc.is_some_and(|last| utc_unix_seconds < last) {
            return Err(CalendarError::ClockWentBackwards);
        }
        self.last_utc = Some(utc_unix_seconds);
        let day = utc_unix_seconds / 86_400;
        let minute = ((utc_unix_seconds % 86_400) / 60) as u16;
        let weekday = ((day + 3) % 7) as u8; // Epoch Thursday, Monday = zero.
        let segments = &self.segments[weekday as usize];
        let segment_index = segments.partition_point(|segment| segment.end_minute <= minute);
        let segment = &segments[segment_index];
        if let Some(window_index) = segment.window_index {
            let window = &self.windows[window_index];
            let digest = sha256(
                format!(
                    "{}:{}:{}:{}",
                    self.revision, window.id, day, segment.first_minute
                )
                .as_bytes(),
            );
            let occurrence = u128::from_le_bytes(digest[..16].try_into().expect("hash prefix"));
            if self.accepted.contains(&occurrence) {
                return Ok(None);
            }
            Ok(Some(ProfileActivation {
                occurrence_id: occurrence,
                window_id: window.id,
                profile_id: window.profile_id,
                day_since_epoch: day,
            }))
        } else {
            Ok(None)
        }
    }
    pub fn acknowledge(&mut self, decision: &ProfileActivation) -> Result<(), CalendarError> {
        let Some(now) = self.last_utc else {
            return Err(CalendarError::StaleDecision);
        };
        if self.preview(now)?.as_ref() != Some(decision) {
            return Err(CalendarError::StaleDecision);
        }
        self.accepted.insert(decision.occurrence_id);
        self.history.push_back(decision.occurrence_id);
        while self.history.len() > self.maximum_history {
            if let Some(old) = self.history.pop_front() {
                self.accepted.remove(&old);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weekly_windows_prioritize_and_apply_once_per_occurrence() {
        let windows = vec![
            WeeklyWindow {
                id: 1,
                weekdays: 1 << 3,
                first_minute: 0,
                end_minute: 1440,
                profile_id: 10,
                priority: 1,
            },
            WeeklyWindow {
                id: 2,
                weekdays: 1 << 3,
                first_minute: 60,
                end_minute: 120,
                profile_id: 20,
                priority: 2,
            },
        ];
        let mut calendar = WeeklyCalendar::new("Etc/UTC", 1, windows, 100).unwrap();
        let baseline = calendar.preview(0).unwrap().unwrap();
        calendar.acknowledge(&baseline).unwrap();
        let decision = calendar.preview(3600).unwrap().unwrap();
        assert_eq!(decision.profile_id, 20);
        assert_eq!(calendar.preview(3601).unwrap(), Some(decision.clone()));
        calendar.acknowledge(&decision).unwrap();
        assert!(calendar.preview(3602).unwrap().is_none());
        let restored = calendar.preview(7200).unwrap().unwrap();
        assert_eq!(restored.profile_id, 10);
        assert_ne!(restored.occurrence_id, baseline.occurrence_id);
        assert_eq!(
            calendar.preview(7100),
            Err(CalendarError::ClockWentBackwards)
        );
    }
    #[test]
    fn unsupported_timezone_is_not_silently_treated_as_utc() {
        assert!(matches!(
            WeeklyCalendar::new("Europe/Rome", 1, vec![], 10),
            Err(CalendarError::UnsupportedTimeZone)
        ));
    }
}
