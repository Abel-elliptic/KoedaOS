//! 起動時間の予定。時間内は画面をつけたままにし、外では画面を消す・スリープする・電源を切る。
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfterHours {
    Screen,
    Sleep,
    Off,
}

/// 休みの期間。月*100+日で、両端を含む。年をまたいでもよい。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Break {
    pub from: u16,
    pub to: u16,
}

impl Break {
    fn has(&self, md: u16) -> bool {
        if self.from <= self.to { (self.from..=self.to).contains(&md) } else { md >= self.from || md <= self.to }
    }
}

/// 毎週
pub const EVERY: u8 = 0b11111;
pub const MAX_BREAKS: usize = 6;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Schedule {
    pub enabled: bool,
    /// 曜日(月曜から)ごとの、その月の第何回か。bit0が第1、bit4が第5
    pub weeks: [u8; 7],
    /// 0時からの分
    pub start: u16,
    pub end: u16,
    /// 日本の祝日を休みにする
    pub skip_holidays: bool,
    /// 毎年の休み
    pub breaks: Vec<Break>,
    pub after: AfterHours,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            enabled: false,
            weeks: [EVERY, EVERY, EVERY, EVERY, EVERY, 0, 0],
            start: 8 * 60,
            end: 17 * 60,
            skip_holidays: false,
            breaks: vec![],
            after: AfterHours::Screen,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub y: i32,
    pub m: u32,
    pub d: u32,
}

/// 1970年1月1日からの日数との変換(グレゴリオ暦)。
fn days(t: Date) -> i64 {
    let y = t.y as i64 - (t.m <= 2) as i64;
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((t.m as i64 + 9) % 12) + 2) / 5 + t.d as i64 - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

fn date(n: i64) -> Date {
    let z = n + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    Date { y: (yoe + era * 400 + (m <= 2) as i64) as i32, m: m as u32, d: (doy - (153 * mp + 2) / 5 + 1) as u32 }
}

impl Date {
    pub fn plus(self, n: i64) -> Date {
        date(days(self) + n)
    }
    /// 0が月曜
    pub fn weekday(self) -> u32 {
        (days(self) + 3).rem_euclid(7) as u32
    }
}

/// 振替休日などを除く、名前のある祝日(2022年以降の規則)。
fn named_holiday(t: Date) -> bool {
    // 春分・秋分の近似式。正式な日付は前年2月の官報で決まる
    let k = (t.y - 1980) as f64;
    let equinox = |base: f64| (base + 0.242194 * k).floor() as i64 - (t.y as i64 - 1980).div_euclid(4);
    let monday = |n: u32| t.weekday() == 0 && t.d.div_ceil(7) == n;
    match t.m {
        1 => t.d == 1 || monday(2),
        2 => t.d == 11 || t.d == 23,
        3 => t.d as i64 == equinox(20.8431),
        4 => t.d == 29,
        5 => (3..=5).contains(&t.d),
        7 => monday(3),
        8 => t.d == 11,
        9 => monday(3) || t.d as i64 == equinox(23.2488),
        10 => monday(2),
        11 => t.d == 3 || t.d == 23,
        _ => false,
    }
}

pub fn is_holiday(t: Date) -> bool {
    if named_holiday(t) {
        return true;
    }
    // 祝日にはさまれた日
    if named_holiday(t.plus(-1)) && named_holiday(t.plus(1)) {
        return true;
    }
    // 日曜の祝日の後、最初の祝日でない日
    (1..=7).map(|n| t.plus(-n)).take_while(|p| named_holiday(*p)).any(|p| p.weekday() == 6)
}

fn valid_md(v: u16) -> bool {
    matches!((v / 100, v % 100), (1 | 3 | 5 | 7 | 8 | 10 | 12, 1..=31) | (4 | 6 | 9 | 11, 1..=30) | (2, 1..=29))
}

impl Schedule {
    pub fn validate(&self) -> Result<(), &'static str> {
        let ok = self.weeks.iter().all(|w| *w <= EVERY)
            && self.start < self.end
            && self.end <= 24 * 60
            && self.breaks.len() <= MAX_BREAKS
            && self.breaks.iter().all(|b| valid_md(b.from) && valid_md(b.to))
            && (!self.enabled || self.weeks != [0; 7]);
        if ok { Ok(()) } else { Err("schedule") }
    }

    pub fn works_on(&self, t: Date) -> bool {
        let on = self.weeks[t.weekday() as usize] >> (t.d.div_ceil(7) - 1) & 1 == 1;
        let md = (t.m * 100 + t.d) as u16;
        on && !self.breaks.iter().any(|b| b.has(md)) && !(self.skip_holidays && is_holiday(t))
    }

    pub fn is_open(&self, n: &Now) -> bool {
        self.enabled && self.works_on(n.date) && (self.start..self.end).contains(&n.minute)
    }

    /// 次に始まる日と、いまからの分数。1年以内になければNone。
    pub fn next_start(&self, n: &Now) -> Option<(Date, i64)> {
        if !self.enabled {
            return None;
        }
        (0..=366).map(|i| (i, n.date.plus(i))).find_map(|(i, t)| {
            let wait = i * 1440 + self.start as i64 - n.minute as i64;
            (wait > 0 && self.works_on(t)).then_some((t, wait))
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Now {
    pub date: Date,
    pub minute: u16,
}

#[cfg(unix)]
/// 端末の時間帯での現在。dateコマンドを使い、時間帯の変更に追従する。
pub fn now() -> Option<Now> {
    let o = std::process::Command::new("/usr/bin/date").arg("+%Y %-m %-d %-H %-M").output().ok()?;
    let v: Vec<i32> = String::from_utf8_lossy(&o.stdout).split_whitespace().filter_map(|x| x.parse().ok()).collect();
    let &[y, m, d, h, min] = v.as_slice() else { return None };
    Some(Now { date: Date { y, m: m as u32, d: d as u32 }, minute: (h * 60 + min) as u16 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(v: u32) -> Date {
        Date { y: (v / 10000) as i32, m: v / 100 % 100, d: v % 100 }
    }
    fn at(v: u32, h: u16, m: u16) -> Now {
        Now { date: d(v), minute: h * 60 + m }
    }
    fn on() -> Schedule {
        // 平日と第4土曜。祝日と12月31日〜1月3日は休み
        Schedule { enabled: true, weeks: [EVERY, EVERY, EVERY, EVERY, EVERY, 0b01000, 0], skip_holidays: true, breaks: vec![Break { from: 1231, to: 103 }], ..Default::default() }
    }

    /// 内閣府の祝日一覧(syukujitsu.csv、2026年12月30日取得)と、2022〜2027年の全日で一致する。
    #[test]
    fn holidays_match_the_official_list() {
        const OFFICIAL: &[u32] = &[
            20220101, 20220110, 20220211, 20220223, 20220321, 20220429, 20220503, 20220504, 20220505,
            20220718, 20220811, 20220919, 20220923, 20221010, 20221103, 20221123, 20230101, 20230102,
            20230109, 20230211, 20230223, 20230321, 20230429, 20230503, 20230504, 20230505, 20230717,
            20230811, 20230918, 20230923, 20231009, 20231103, 20231123, 20240101, 20240108, 20240211,
            20240212, 20240223, 20240320, 20240429, 20240503, 20240504, 20240505, 20240506, 20240715,
            20240811, 20240812, 20240916, 20240922, 20240923, 20241014, 20241103, 20241104, 20241123,
            20250101, 20250113, 20250211, 20250223, 20250224, 20250320, 20250429, 20250503, 20250504,
            20250505, 20250506, 20250721, 20250811, 20250915, 20250923, 20251013, 20251103, 20251123,
            20251124, 20260101, 20260112, 20260211, 20260223, 20260320, 20260429, 20260503, 20260504,
            20260505, 20260506, 20260720, 20260811, 20260921, 20260922, 20260923, 20261012, 20261103,
            20261123, 20270101, 20270111, 20270211, 20270223, 20270321, 20270322, 20270429, 20270503,
            20270504, 20270505, 20270719, 20270811, 20270920, 20270923, 20271011, 20271103, 20271123,
        ];
        let (mut t, mut found) = (d(20220101), vec![]);
        while t.y < 2028 {
            if is_holiday(t) {
                found.push(t.y as u32 * 10000 + t.m * 100 + t.d);
            }
            t = t.plus(1);
        }
        assert_eq!(found, OFFICIAL);
    }

    #[test]
    fn dates_round_trip() {
        for n in -1000..60000 {
            assert_eq!(days(date(n)), n);
        }
        assert_eq!(d(20261230).weekday(), 2);
    }

    #[test]
    fn weekly_hours() {
        let s = on();
        assert!(!s.is_open(&at(20270104, 7, 59)) && s.is_open(&at(20270104, 8, 0)));
        assert!(s.is_open(&at(20270104, 16, 59)) && !s.is_open(&at(20270104, 17, 0)));
        // 2027年1月の土曜は2,9,16,23,30。第4の23日だけ開く
        let open: Vec<u32> = [2, 9, 16, 23, 30].into_iter().filter(|x| s.works_on(d(20270100 + x))).collect();
        assert_eq!(open, [23]);
        assert!(!s.works_on(d(20270124)));
        assert!(!s.works_on(d(20270111)));
        assert!(!s.works_on(d(20270322)));
    }

    #[test]
    fn year_end_break() {
        let s = on();
        // 2026年12月30日(水)は営業、31日(木)から3日(日)まで休み、次は1月4日(月)8時
        assert!(s.works_on(d(20261230)));
        assert!(!s.works_on(d(20261231)));
        assert_eq!(s.next_start(&at(20261230, 17, 0)), Some((d(20270104), 5 * 1440 - 9 * 60)));
        // 4日が平日の年でも、3日までは休み
        assert!(!s.works_on(d(20280103)) && s.works_on(d(20280104)));
    }

    #[test]
    fn any_weekday_and_several_breaks() {
        // 第1・第3月曜と毎週日曜。お盆と年末年始は休み
        let s = Schedule {
            enabled: true,
            weeks: [0b00101, 0, 0, 0, 0, 0, EVERY],
            breaks: vec![Break { from: 813, to: 816 }, Break { from: 1228, to: 105 }],
            ..Default::default()
        };
        let open: Vec<u32> = (1..=31).filter(|x| s.works_on(d(20270800 + x))).collect();
        assert_eq!(open, [1, 2, 8, 22, 29]);
        assert!(!s.works_on(d(20270103)) && s.works_on(d(20270110)));
    }

    #[test]
    fn bad_schedules_are_rejected() {
        assert!(on().validate().is_ok());
        assert!(Schedule { start: 1020, end: 480, ..on() }.validate().is_err());
        assert!(Schedule { breaks: vec![Break { from: 1131, to: 103 }], ..on() }.validate().is_err());
        assert!(Schedule { weeks: [0; 7], ..on() }.validate().is_err());
        assert!(Schedule { weeks: [32, 0, 0, 0, 0, 0, 0], ..on() }.validate().is_err());
        assert!(Schedule { breaks: vec![Break { from: 101, to: 102 }; 7], ..on() }.validate().is_err());
    }
}
