// SPDX-License-Identifier: Apache-2.0
//! The clock: what the time is in words, and where it is on the screen.

use super::*;

const WEEKDAYS: [&str; 7] = [
    "mandag", "tirsdag", "onsdag", "torsdag", "fredag", "lørdag", "søndag",
];
const MONTHS: [&str; 12] = [
    "januar",
    "februar",
    "mars",
    "april",
    "mai",
    "juni",
    "juli",
    "august",
    "september",
    "oktober",
    "november",
    "desember",
];

/// Days from 1 January 1970 to the date, for years after it.
fn days_to(year: u64, month: u64, day: u64) -> u64 {
    let year = if month <= 2 { year - 1 } else { year };
    let from_march = (month + 9) % 12;
    let day_of_year = (153 * from_march + 2) / 5 + day - 1;
    let of_cycle = year % 400;
    year / 400 * 146_097 + of_cycle * 365 + of_cycle / 4 - of_cycle / 100 + day_of_year - 719_468
}

/// The year `days` after 1 January 1970 falls in.
fn year_of(days: u64) -> u64 {
    let z = days + 719_468;
    let day = z % 146_097;
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day_of_year = day - (365 * year + year / 4 - year / 100);
    // January and February belong to the year after the one that began in March.
    z / 146_097 * 400 + year + u64::from((5 * day_of_year + 2) / 153 >= 10)
}

/// What a clock on a wall in Norway shows, as seconds since 1970, when the machine's
/// clock says `utc`. One hour ahead, and two from the last Sunday of March to the last
/// Sunday of October, changing at 01:00 UTC.
pub fn norwegian_time(utc: u64) -> u64 {
    let year = year_of(utc / 86_400);
    let change = |month| {
        let last = days_to(year, month, 31);
        // 1 January 1970 was a Thursday: day 3 counted from Monday.
        let sunday = last - (last + 4) % 7;
        sunday * 86_400 + 3600
    };
    let summer = utc >= change(3) && utc < change(10);
    utc + if summer { 7200 } else { 3600 }
}

/// The words for `seconds` since 1970 on the wall clock: the time, the date for the big
/// clock and the short date for the top bar.
fn words(seconds: u64, hour12: bool) -> (String, String, String) {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let (hour, minute) = (rest / 3600, rest / 60 % 60);
    let time = match hour12 {
        // Twelve at night and at noon are twelve, not nought.
        true => {
            let half = if hour < 12 { "a.m." } else { "p.m." };
            format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
        }
        false => format!("{hour:02}:{minute:02}"),
    };
    // 1 January 1970 was a Thursday.
    let weekday = WEEKDAYS[((days + 3) % 7) as usize];
    // Years counted from 1 March of year 0, in cycles of 400 years.
    let z = days + 719_468;
    let day = z % 146_097;
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day_of_year = day - (365 * year + year / 4 - year / 100);
    let from_march = (5 * day_of_year + 2) / 153;
    let date = day_of_year - (153 * from_march + 2) / 5 + 1;
    let month = MONTHS[((from_march + 2) % 12) as usize];
    let mut name = String::from(weekday);
    if let Some(first) = name.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let short: String = month.chars().take(3).collect();
    let short_day: String = weekday.chars().take(3).collect();
    let dot = if month.len() > 3 { "." } else { "" };
    (
        time,
        format!("{name} {date}. {month}"),
        format!("{short_day}. {date}. {short}{dot}"),
    )
}

/// The parts of the screen that the clock can draw on, for tests that compare the rest.
pub fn clock_areas(w: i32, h: i32) -> [Rect; 2] {
    let k = scale_for(w as u32, h as u32) as i32;
    [
        Rect::new(w / 2 - 110 * k, 0, 220 * k, panel_h(k) - k),
        Rect::new(w - 296 * k, panel_h(k) + 4 * k, 280 * k, 158 * k),
    ]
}

impl Desktop {
    /// Shows this many seconds since 1970, as a clock on the wall counts them.
    pub fn set_wall_seconds(&mut self, seconds: u64) {
        self.wall_seconds = seconds;
        self.wall_time = Some(words(seconds, self.prefs.hour12()));
    }

    /// Changes the smaller choices, and writes the time anew if that changed how.
    pub(crate) fn set_prefs(&mut self, prefs: crate::prefs::Prefs) {
        self.prefs = prefs;
        if self.wall_time.is_some() {
            self.wall_time = Some(words(self.wall_seconds, prefs.hour12()));
        }
    }

    /// The time and date in the middle of the top bar.
    pub(crate) fn draw_bar_clock(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        let Some((time, _, short)) = &self.wall_time else {
            return;
        };
        let bold = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
        let regular = style(ts::CAPTION, ts::WEIGHT_REGULAR, k);
        let short = if self.prefs.date() {
            short.as_str()
        } else {
            ""
        };
        let gap = if short.is_empty() { 0 } else { 8 * k };
        let (dw, tw) = (text_w(short, regular), text_w(time, bold));
        let x = (c.width() - dw - gap - tw) / 2;
        let y = (panel_h(k) + 10 * k) / 2;
        draw_text(c, short, x, y, regular, p.text);
        draw_text(c, time, x + dw + gap, y, bold, p.text);
    }

    /// The big clock on the wallpaper, at the right.
    pub(crate) fn draw_big_clock(&self, c: &mut Canvas<'_>, k: i32, p: &Palette) {
        let Some((time, date, _)) = &self.wall_time else {
            return;
        };
        let right = c.width() - 36 * k;
        let top = panel_h(k) + 26 * k;
        let big = style(84, ts::WEIGHT_THIN, k);
        let body = style(ts::BODY, ts::WEIGHT_REGULAR, k);
        for (text, face, y) in [(time, big, top + 66 * k), (date, body, top + 98 * k)] {
            let x = right - text_w(text, face);
            look::text_on_wallpaper(c, p, text, (x, y), face, k);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_dates_in_norwegian() {
        let check = |seconds, time: &str, date: &str, short: &str| {
            let (t, d, s) = words(seconds, false);
            assert_eq!((t.as_str(), d.as_str(), s.as_str()), (time, date, short));
        };
        check(
            1_794_701_565,
            "00:12",
            "Søndag 15. november",
            "søn. 15. nov.",
        );
        check(951_868_799, "23:59", "Tirsdag 29. februar", "tir. 29. feb.");
        check(951_868_800, "00:00", "Onsdag 1. mars", "ons. 1. mar.");
        check(946_684_800, "00:00", "Lørdag 1. januar", "lør. 1. jan.");
        check(0, "00:00", "Torsdag 1. januar", "tor. 1. jan.");
        // Neither the far future nor nonsense may break it.
        let _ = words(u64::MAX / 2, false);
    }

    fn drawn(d: &Desktop, w: i32, h: i32) -> Vec<u32> {
        let mut px = vec![0x0040_4040; (w * h) as usize];
        let mut c = Canvas::new(&mut px, w as u32, h as u32).unwrap();
        d.render_over(&mut c);
        px
    }

    /// No date is too long for its place, at either scale.
    #[test]
    fn the_clock_stays_in_its_areas() {
        for (w, h) in [(1024, 768), (2560, 1440)] {
            let k = scale_for(w as u32, h as u32) as i32;
            let [bar, wall] = clock_areas(w, h);
            for day in 0..366 {
                let (time, date, short) = words(day * 86_400 + 20 * 3600, false);
                let caption = style(ts::CAPTION, ts::WEIGHT_BOLD, k);
                assert!(text_w(&short, caption) + 8 * k + text_w(&time, caption) <= bar.w);
                assert!(text_w(&date, style(ts::BODY, ts::WEIGHT_REGULAR, k)) + 20 * k <= wall.w);
                let mut d = Desktop::new();
                d.set_viewport(w, h);
                let plain = drawn(&d, w, h);
                d.set_wall_seconds(day * 86_400 + 20 * 3600);
                if day % 61 == 0 {
                    for (i, (a, b)) in plain.iter().zip(&drawn(&d, w, h)).enumerate() {
                        let (x, y) = (i as i32 % w, i as i32 / w);
                        assert!(a == b || inside(bar, x, y) || inside(wall, x, y), "{x},{y}");
                    }
                }
                assert!(text_w(&time, style(84, ts::WEIGHT_THIN, k)) + 20 * k <= wall.w);
            }
        }
    }
}
