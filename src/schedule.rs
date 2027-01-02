//! 바꾸는 시각 계산. Worker(worker/worker.mjs)와 같은 규칙이다: 적용한 날 자정부터 주기만큼씩 센다.
//! 시각은 모두 밀리초다.
use chrono::{DateTime, Days, Local, NaiveTime, TimeZone};
use serde::{Deserialize, Serialize};

/// Worker가 깨어나는 간격
const SLOT: i64 = 30 * 60 * 1000;
/// 늦었다고 보기 전에 기다리는 시간. Cloudflare가 예약을 반영하는 데 15분, Gravatar 응답이 바뀌는 데 5분까지 걸린다
const GRACE: i64 = 20 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Schedule {
    /// 세기 시작하는 시각
    pub start: i64,
    /// 주기. 30분이 몇 칸인지로 센다 (1~48)
    pub every: i64,
    /// Worker에 적용한 시각
    pub applied: i64,
}

impl Schedule {
    // shortcut: 서머타임이 있는 곳은 시계를 바꾼 뒤 1시간씩 밀린다. 주기를 다시 적용하면 맞고, 문의가 오면 Worker가 시간대로 계산하게 바꾼다
    pub fn new<Tz: TimeZone>(every: i64, now: DateTime<Tz>) -> Self {
        let midnight = now.with_time(NaiveTime::MIN).earliest();
        let midnight = midnight.as_ref().unwrap_or(&now).timestamp_millis();
        Self {
            // Worker는 세계 표준시로 30분마다 깨어난다. 네팔처럼 15분이 어긋나는 곳도 그 시각에 맞춘다
            start: midnight - midnight.rem_euclid(SLOT),
            every,
            applied: now.timestamp_millis(),
        }
    }

    /// `now` 다음에 오는 차례
    pub fn next(&self, now: i64) -> i64 {
        self.last(now) + self.every * SLOT
    }

    /// `now`까지 온 차례 가운데 마지막
    fn last(&self, now: i64) -> i64 {
        now - (now - self.start).rem_euclid(self.every * SLOT)
    }

    /// 차례가 지났는데 사진이 그대로인가. `changed`는 사진이 마지막으로 바뀐 시각이다
    pub fn missed(&self, now: i64, changed: Option<i64>) -> bool {
        let due = self.last(now - GRACE);
        due > self.applied + GRACE && changed.is_none_or(|changed| changed < due)
    }
}

/// 슬라이더 칸(0~24)을 주기로. 0은 30분, 나머지는 시간이다
pub fn every_at(step: f32) -> i64 {
    (step.round() as i64 * 2).max(1)
}

pub fn step_of(every: i64) -> f32 {
    (every / 2) as f32
}

pub fn every_text(every: i64) -> String {
    match every {
        1 => "30분마다".into(),
        every => format!("{}시간마다", every / 2),
    }
}

/// `2시간 46분 뒤`. 분은 올린다
pub fn remaining_text(left: i64) -> String {
    let minutes = (left + 59_999) / 60_000;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}분 뒤"),
        (hours, 0) => format!("{hours}시간 뒤"),
        (hours, minutes) => format!("{hours}시간 {minutes}분 뒤"),
    }
}

/// `오늘 18:00`, `12월 30일 21:00`
pub fn time_text<Tz: TimeZone>(at: DateTime<Tz>, now: DateTime<Tz>) -> String {
    let (at, today) = (at.naive_local(), now.date_naive());
    let day = if at.date() == today {
        "오늘".into()
    } else if Some(at.date()) == today.checked_add_days(Days::new(1)) {
        "내일".into()
    } else if Some(at.date()) == today.checked_sub_days(Days::new(1)) {
        "어제".into()
    } else {
        at.format("%-m월 %-d일").to_string()
    };
    format!("{day} {}", at.format("%H:%M"))
}

pub fn local(at: i64) -> DateTime<Local> {
    DateTime::from_timestamp_millis(at)
        .unwrap_or_default()
        .with_timezone(&Local)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::FixedOffset;

    const HOUR: i64 = 2 * SLOT;

    fn at(text: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(text).unwrap()
    }

    #[test]
    fn turns_are_counted_from_local_midnight() {
        let applied = at("2027-01-01T21:14:00+09:00");
        let midnight = at("2027-01-01T00:00:00+09:00").timestamp_millis();
        for (every, next) in [
            (1, "2027-01-01T21:30:00+09:00"),
            (6, "2027-01-02T00:00:00+09:00"),
            (10, "2027-01-02T01:00:00+09:00"), // 5시간: 00 05 10 15 20 01
            (12, "2027-01-02T00:00:00+09:00"),
            (48, "2027-01-02T00:00:00+09:00"),
        ] {
            let schedule = Schedule::new(every, applied);
            assert_eq!(schedule.start, midnight);
            assert_eq!(
                schedule.next(applied.timestamp_millis()),
                at(next).timestamp_millis()
            );
        }
        // 차례인 시각의 다음은 한 주기 뒤다
        let schedule = Schedule::new(12, applied);
        let six = at("2027-01-02T06:00:00+09:00").timestamp_millis();
        assert_eq!(schedule.next(six), six + 6 * HOUR);
    }

    #[test]
    fn a_quarter_hour_time_zone_still_matches_the_worker() {
        // 네팔의 자정은 Worker가 깨어나는 두 시각 사이에 있어서 15분 이른 23:45에 바뀐다
        let applied = at("2027-01-01T12:00:00+05:45");
        assert_eq!(
            Schedule::new(48, applied).next(applied.timestamp_millis()),
            at("2027-01-01T23:45:00+05:45").timestamp_millis()
        );
    }

    #[test]
    fn a_turn_is_missed_only_after_the_grace_time() {
        let schedule = Schedule::new(6, at("2027-01-01T21:14:00+09:00"));
        let due = at("2027-01-02T00:00:00+09:00").timestamp_millis();
        let before = Some(due - HOUR);
        assert!(!schedule.missed(due + GRACE - 1, before));
        assert!(schedule.missed(due + GRACE, before));
        assert!(schedule.missed(due + GRACE, None));
        assert!(!schedule.missed(due + GRACE, Some(due + 56_000)));
        // 적용하기 전에 지나간 차례와 적용 직후의 차례는 세지 않는다
        let late = Schedule::new(6, at("2027-01-01T23:50:00+09:00"));
        assert!(!late.missed(due + GRACE, before));
        assert!(late.missed(due + 3 * HOUR + GRACE, before));
    }

    #[test]
    fn the_slider_has_25_intervals() {
        let all: Vec<_> = (0..=24).map(|step| every_at(step as f32)).collect();
        assert_eq!(all[..3], [1, 2, 4]);
        assert_eq!(all[24], 48);
        for (step, every) in all.iter().enumerate() {
            assert_eq!(step_of(*every), step as f32);
        }
        assert_eq!(every_text(1), "30분마다");
        assert_eq!(every_text(6), "3시간마다");
    }

    #[test]
    fn times_read_naturally() {
        assert_eq!(remaining_text(2 * HOUR + 46 * 60_000), "2시간 46분 뒤");
        assert_eq!(remaining_text(3 * HOUR), "3시간 뒤");
        assert_eq!(remaining_text(1), "1분 뒤");
        let now = at("2027-01-01T21:14:00+09:00");
        for (time, text) in [
            ("2027-01-01T21:30:00+09:00", "오늘 21:30"),
            ("2027-01-02T00:00:00+09:00", "내일 00:00"),
            ("2026-12-31T18:17:56+09:00", "어제 18:17"),
            ("2026-12-30T09:00:00+09:00", "12월 30일 09:00"),
        ] {
            assert_eq!(time_text(at(time), now), text);
        }
    }
}
