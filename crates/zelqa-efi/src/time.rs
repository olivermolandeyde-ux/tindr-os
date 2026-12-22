// SPDX-License-Identifier: Apache-2.0
//! `EFI_TIME` (UEFI 2.10, 8.3): what the machine's own clock says.

/// The date and time as `GetTime` returns them, in the machine's local time.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Time {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub pad1: u8,
    pub nanosecond: u32,
    /// Minutes from UTC, or 2047 when the clock simply runs on local time.
    pub time_zone: i16,
    pub daylight: u8,
    pub pad2: u8,
}

impl Time {
    /// Seconds from 1970 to this time as the clock on the wall shows it, or `None` when
    /// the firmware returned something that is not a date.
    pub fn wall_seconds(&self) -> Option<u64> {
        let leap = self.year.is_multiple_of(4)
            && (!self.year.is_multiple_of(100) || self.year.is_multiple_of(400));
        let days = match self.month {
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            1..=12 => 31,
            _ => return None,
        };
        if !(1998..=9999).contains(&self.year)
            || !(1..=days).contains(&self.day)
            || self.hour > 23
            || self.minute > 59
            || self.second > 59
        {
            return None;
        }
        // Count years from March, so that the leap day is the last day of a year.
        let month = u64::from(self.month);
        let year = u64::from(self.year) - u64::from(month < 3);
        let from_march = (month + 9) % 12;
        let day_of_year = (153 * from_march + 2) / 5 + u64::from(self.day) - 1;
        let all_days = year * 365 + year / 4 - year / 100 + year / 400 + day_of_year;
        // 719 468 days from 1 March of year 0 to 1 January 1970.
        let days = all_days - 719_468;
        let minutes = u64::from(self.hour) * 60 + u64::from(self.minute);
        Some(days * 86_400 + minutes * 60 + u64::from(self.second))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(date: (u16, u8, u8), time: (u8, u8, u8)) -> Option<u64> {
        Time {
            year: date.0,
            month: date.1,
            day: date.2,
            hour: time.0,
            minute: time.1,
            second: time.2,
            ..Time::default()
        }
        .wall_seconds()
    }

    #[test]
    fn known_dates_and_broken_ones() {
        assert_eq!(core::mem::size_of::<Time>(), 16);
        assert_eq!(at((2000, 1, 1), (0, 0, 0)), Some(946_684_800));
        assert_eq!(at((2000, 2, 29), (23, 59, 59)), Some(951_868_799));
        assert_eq!(at((2026, 11, 15), (0, 12, 45)), Some(1_794_701_565));
        for (date, time) in [
            ((0, 0, 0), (0, 0, 0)),
            ((2026, 2, 29), (0, 0, 0)),
            ((2026, 13, 1), (0, 0, 0)),
            ((2026, 1, 1), (24, 0, 0)),
            ((2026, 1, 1), (0, 60, 0)),
            ((2026, 4, 31), (0, 0, 0)),
        ] {
            assert_eq!(at(date, time), None, "{date:?} {time:?}");
        }
    }

    /// Every day from 1998 to 2100 is one day after the day before it.
    #[test]
    fn days_follow_each_other() {
        let mut last = at((1998, 1, 1), (12, 0, 0)).unwrap() - 86_400;
        for year in 1998..=2100 {
            for month in 1..=12 {
                for day in 1..=31 {
                    if let Some(now) = at((year, month, day), (12, 0, 0)) {
                        assert_eq!(now, last + 86_400, "{year}-{month}-{day}");
                        last = now;
                    }
                }
            }
        }
    }
}
