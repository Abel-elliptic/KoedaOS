use std::io::Write;
use std::process::{Command, Stdio};

pub type Res<T> = Result<T, String>;

/// 失敗を短い識別子に変え、詳細はジャーナルにだけ残す。
pub trait Ctx<T> {
    fn ctx(self, code: &str) -> Res<T>;
}
impl<T, E: std::fmt::Display> Ctx<T> for Result<T, E> {
    fn ctx(self, code: &str) -> Res<T> {
        self.map_err(|e| {
            eprintln!("{code}: {e}");
            code.to_string()
        })
    }
}

/// シェルを介さず絶対パスで実行する。stdinに渡す秘密はログに出さない。
pub fn run(cmd: &str, args: &[&str], stdin: Option<&[u8]>) -> Res<String> {
    debug_assert!(cmd.starts_with('/'));
    let mut child = Command::new(cmd)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin")
        .env("LC_ALL", "C.UTF-8")
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ctx("spawn")?;
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let _ = pipe.write_all(data);
    }
    let out = child.wait_with_output().ctx("wait")?;
    if !out.status.success() {
        eprintln!("{cmd}: {} {}", out.status, String::from_utf8_lossy(&out.stderr).trim());
        return Err(format!("command_failed:{}", out.status.code().unwrap_or(-1)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn systemctl(args: &[&str]) -> Res<String> {
    run("/usr/bin/systemctl", args, None)
}

pub fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|s| s.trim().to_string())
}

/// 同じディレクトリに書いてから置き換える。電源断で壊れた中途半端なファイルを残さない。
pub fn write_atomic(path: &str, data: &[u8]) -> Res<()> {
    let tmp = format!("{path}.tmp");
    let mut f = std::fs::File::create(&tmp).ctx("write")?;
    f.write_all(data).ctx("write")?;
    f.sync_all().ctx("write")?;
    std::fs::rename(&tmp, path).ctx("write")
}
