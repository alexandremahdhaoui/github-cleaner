// Copyright 2026 Alexandre Mahdhaoui
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

pub fn utc_minute(unix_seconds: i64) -> String {
    match jiff::Timestamp::from_second(unix_seconds) {
        Ok(stamp) => stamp.strftime("%Y-%m-%d %H:%M UTC").to_string(),
        Err(_) => format!("unix time {unix_seconds}"),
    }
}

pub fn utc_file_stamp(unix_seconds: i64) -> String {
    match jiff::Timestamp::from_second(unix_seconds) {
        Ok(stamp) => stamp.strftime("%Y-%m-%dT%H-%M-%SZ").to_string(),
        Err(_) => format!("unix-{unix_seconds}"),
    }
}

pub fn age_text(now: i64, then: i64) -> String {
    let seconds = now.saturating_sub(then).max(0);
    match seconds {
        s if s < 3_600 => format!("{} min", s / 60),
        s if s < 172_800 => format!("{} h", s / 3_600),
        s => format!("{} days", s / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_prints_in_utc_to_the_minute_and_as_a_file_stamp() {
        assert_eq!(utc_minute(1_789_057_984), "2026-09-10 16:33 UTC");
        assert_eq!(utc_file_stamp(1_789_057_984), "2026-09-10T16-33-04Z");
    }

    #[test]
    fn an_age_uses_minutes_then_hours_then_days() {
        assert_eq!(age_text(4_000, 1_000), "50 min");
        assert_eq!(age_text(100_000, 0), "27 h");
        assert_eq!(age_text(8_640_000, 0), "100 days");
        assert_eq!(age_text(0, 500), "0 min");
    }
}
