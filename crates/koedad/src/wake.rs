//! 本体の時計(RTC)に、次の開始時刻で起きるよう予約する。電源を切った状態から起きるかは機種による。
//! 24時間より先を予約できない時計が多いので、その場合は途中で一度起きて予約し直す。
use crate::util::*;
use koeda_common::schedule::{now, Schedule};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

const ALARM: &str = "/sys/class/rtc/rtc0/wakealarm";
const CLOCK: &str = "/sys/class/rtc/rtc0/since_epoch";
/// 先の予約を断られたときの、1回分の長さ(秒)
const STEP: i64 = 23 * 3600;

pub fn supported() -> bool {
    std::path::Path::new(ALARM).exists()
}

fn secs(path: &str) -> Option<i64> {
    read(path).and_then(|v| v.parse().ok())
}

/// 次の開始時刻までの秒数
fn until_start(s: &Schedule) -> Option<i64> {
    let (t, _) = s.next_start(&now()?)?;
    let at = format!("{:04}-{:02}-{:02} {:02}:{:02}", t.y, t.m, t.d, s.start / 60, s.start % 60);
    let t: i64 = run("/usr/bin/date", &["-d", &at, "+%s"], None).ok()?.trim().parse().ok()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
    Some(t - now).filter(|w| *w > 0)
}

fn set(wait: i64) -> std::io::Result<()> {
    // 予約が残っていると上書きできないので、先に消す
    let _ = std::fs::write(ALARM, "0");
    // RTC自体の時刻がずれていても正しく起きるよう、いまからの秒数で渡す
    std::fs::write(ALARM, format!("+{wait}"))
}

/// 今の予約が次の開始時刻と合っていなければ、予約し直す。
/// 時計が後から補正されることがあるので、前回の計算ではなく実際の予約と比べる。
pub fn arm(s: &Schedule) {
    static ONE: Mutex<()> = Mutex::new(());
    static LIMITED: AtomicBool = AtomicBool::new(false);
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(rtc) = supported().then(|| secs(CLOCK)).flatten() else { return };
    let ahead = secs(ALARM).map(|a| a - rtc);
    let Some(wait) = until_start(s) else {
        if ahead.is_some() {
            let _ = std::fs::write(ALARM, "0");
        }
        return;
    };
    // 試験では、中継ぎを短くして確かめる
    let step = secs("/etc/koeda-wake-step").unwrap_or(STEP);
    let relay = wait > step && (LIMITED.load(Ordering::Relaxed) || step != STEP);
    if ahead.is_some_and(|a| if relay { (step * 9 / 10..=step).contains(&a) } else { (a - wait).abs() <= 3 }) {
        return;
    }
    let mut r = set(if relay { step } else { wait });
    if r.is_err() && !relay && wait > step {
        LIMITED.store(true, Ordering::Relaxed);
        r = set(step);
    }
    if let Err(e) = r {
        eprintln!("wakealarm: {e}");
    }
}

/// 開始時刻か、人の操作で起きるまで眠る。中継ぎで起きただけなら、予約し直してまた眠る。
pub fn sleep(schedule: impl Fn() -> Schedule) {
    static BUSY: AtomicBool = AtomicBool::new(false);
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    loop {
        let s = schedule();
        arm(&s);
        let alarm = secs(ALARM);
        if systemctl(&["start", "systemd-suspend.service"]).is_err() {
            break;
        }
        // 予約の時刻より前に起きたなら、人が起こした
        let by_alarm = matches!((alarm, secs(CLOCK)), (Some(a), Some(c)) if (0..60).contains(&(c - a)));
        let open = now().is_none_or(|n| s.is_open(&n));
        if !by_alarm || open || until_start(&s).is_none_or(|w| w <= 120) {
            break;
        }
    }
    BUSY.store(false, Ordering::SeqCst);
}
