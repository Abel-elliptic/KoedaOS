//! 画面側とkoedadの間の通信形式と、入力の検査。
pub mod schedule;

use schedule::Schedule;
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::{io::{BufRead, BufReader, Read, Write}, os::unix::net::UnixStream, time::Duration};

pub const SOCKET: &str = "/run/koeda/koedad.sock";
/// 1回の要求・応答の上限。これを超えたら切断する。
pub const MAX_MESSAGE: u64 = 64 * 1024;
pub const PIN_MIN: usize = 6;
pub const PIN_MAX: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// 保存領域がまだない(初回起動)
    Setup,
    /// 保存領域はあるが未解錠
    Locked,
    /// 利用中
    Ready,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub lang: String,
    pub keymap: String,
    pub timezone: String,
    pub volume: u8,
    /// 画面倍率(%)
    pub scale: u16,
    /// 0は自動ロックなし
    pub autolock_min: u16,
    pub bluetooth: bool,
    /// ALSAのカードID。空なら自動
    pub audio_card: String,
    pub schedule: Schedule,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            lang: "ja".into(),
            keymap: "jp".into(),
            timezone: "Asia/Tokyo".into(),
            volume: 60,
            scale: 100,
            autolock_min: 10,
            bluetooth: false,
            audio_card: String::new(),
            schedule: Schedule::default(),
        }
    }
}

pub const LANGS: [&str; 2] = ["ja", "en"];
pub const KEYMAPS: [&str; 2] = ["jp", "us"];
pub const SCALES: [u16; 5] = [100, 125, 150, 175, 200];

impl Settings {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !LANGS.contains(&self.lang.as_str()) {
            return Err("lang");
        }
        if !KEYMAPS.contains(&self.keymap.as_str()) {
            return Err("keymap");
        }
        if !valid_timezone(&self.timezone) {
            return Err("timezone");
        }
        if self.volume > 100 {
            return Err("volume");
        }
        if !SCALES.contains(&self.scale) {
            return Err("scale");
        }
        if self.autolock_min > 120 {
            return Err("autolock");
        }
        if self.audio_card.len() > 32
            || !self.audio_card.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err("audio_card");
        }
        self.schedule.validate()
    }
}

/// zoneinfo配下の相対名だけを許す("Asia/Tokyo" など)。
pub fn valid_timezone(tz: &str) -> bool {
    !tz.is_empty()
        && tz.len() <= 64
        && tz.split('/').all(|p| {
            !p.is_empty()
                && p.starts_with(|c: char| c.is_ascii_alphabetic())
                && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+'))
        })
}

pub fn valid_pin(pin: &str) -> bool {
    let n = pin.chars().count();
    n >= PIN_MIN && pin.len() <= PIN_MAX && !pin.chars().any(char::is_control) && !weak_pin(pin)
}

/// 同じ文字の繰り返しと、連番だけのPINを弾く。
pub fn weak_pin(pin: &str) -> bool {
    let c: Vec<i64> = pin.chars().map(|c| c as i64).collect();
    let same_step = |d: i64| c.windows(2).all(|w| w[1] - w[0] == d);
    same_step(0) || same_step(1) || same_step(-1)
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Status,
    /// 保存領域を作ってPINを設定する。今の起動ディスクの空き領域を使う
    Setup { pin: String },
    /// 保存せずに試す
    Try,
    Unlock { pin: String },
    /// 画面ロックの解除用。保存領域の状態は変えない
    VerifyPin { pin: String },
    ChangePin { old: String, new: String },
    /// パネルの準備ができたのでブラウザを起動する
    SessionReady,
    SetSettings { settings: Settings },
    WifiScan,
    WifiConnect { ssid: String, passphrase: Option<String> },
    WifiForget { ssid: String },
    BtScan,
    BtPair { address: String },
    BtRemove { address: String },
    SetBrightness { percent: u8 },
    Timezones,
    AudioCards,
    InstallTargets,
    Install { disk: String },
    UsbEject,
    UpdateCheck,
    UpdateApply,
    /// 全データの消去
    FactoryReset { pin: String },
    /// 次の開始時刻に起きるよう予約してスリープする
    Suspend,
    PowerOff,
    Reboot,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    pub phase: Phase,
    /// 保存しないお試し利用中
    pub ephemeral: bool,
    /// 取り外せるディスクから起動した
    pub removable: bool,
    pub version: String,
    pub settings: Settings,
    pub online: bool,
    pub wired: bool,
    pub ssid: Option<String>,
    pub battery: Option<u8>,
    pub charging: bool,
    pub brightness: Option<u8>,
    pub usb: bool,
    pub mem_total_mb: u64,
    pub mem_available_mb: u64,
    pub disk_free_mb: Option<u64>,
    pub update_ready: Option<String>,
    /// 導入・更新の進み具合(%)
    pub progress: Option<u8>,
    /// 決めた時刻に自分で起きられる機器か
    pub wakes: bool,
    /// Bluetoothキーボードで入力してもらう番号
    pub bt_passkey: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WifiNetwork {
    pub ssid: String,
    pub secure: bool,
    pub known: bool,
    pub connected: bool,
    /// 0〜100
    pub signal: u8,
    /// 企業向け(802.1X)などPIN画面からは接続できない方式
    pub supported: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BtDevice {
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Disk {
    pub name: String,
    pub model: String,
    pub size_mb: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioCard {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub data: serde_json::Value,
}

/// koedadを1回呼ぶ。エラーは機械向けの短い識別子で返る。
#[cfg(unix)]
pub fn call<T: serde::de::DeserializeOwned>(req: &Request, timeout: Duration) -> Result<T, String> {
    let io = |_| "daemon_unreachable".to_string();
    let mut s = UnixStream::connect(SOCKET).map_err(io)?;
    s.set_read_timeout(Some(timeout)).map_err(io)?;
    s.set_write_timeout(Some(Duration::from_secs(5))).map_err(io)?;
    let mut line = serde_json::to_vec(req).map_err(|e| e.to_string())?;
    line.push(b'\n');
    let sent = s.write_all(&line);
    line.fill(0);
    sent.map_err(io)?;
    let mut buf = String::new();
    BufReader::new(s.take(4 * 1024 * 1024)).read_line(&mut buf).map_err(io)?;
    parse(&buf)
}

/// 応答を結果に直す。
pub fn parse<T: serde::de::DeserializeOwned>(line: &str) -> Result<T, String> {
    let r: Response = serde_json::from_str(line).map_err(|_| "bad_response".to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "unknown".into()));
    }
    serde_json::from_value(r.data).map_err(|_| "bad_response".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timezone_rejects_traversal() {
        assert!(valid_timezone("Asia/Tokyo"));
        assert!(valid_timezone("America/Argentina/Buenos_Aires"));
        assert!(valid_timezone("Etc/GMT+9"));
        for bad in ["", "/etc/passwd", "../../etc/shadow", "Asia/../x", "Asia//Tokyo", "Asia/Tokyo\n", ".", "Asia/.."] {
            assert!(!valid_timezone(bad), "{bad:?}");
        }
    }

    #[test]
    fn pin_rules() {
        assert!(valid_pin("482915"));
        assert!(valid_pin("さくら咲く春の日"));
        for bad in ["", "12345", "123456", "654321", "111111", "48291\n5"] {
            assert!(!valid_pin(bad), "{bad:?}");
        }
        assert!(!valid_pin(&"a1".repeat(65)));
    }

    #[test]
    fn settings_validation() {
        assert!(Settings::default().validate().is_ok());
        let bad = Settings { audio_card: "x\"; rm".into(), ..Default::default() };
        assert!(bad.validate().is_err());
        let bad = Settings { scale: 110, ..Default::default() };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn unknown_commands_and_fields_are_rejected() {
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"exec","x":1}"#).is_err());
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"unlock","pin":"1","x":1}"#).is_err());
        assert!(serde_json::from_str::<Request>(r#"{"cmd":"unlock","pin":"1"}"#).is_ok());
    }
}
