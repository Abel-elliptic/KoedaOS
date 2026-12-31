//! ディスクの配置: 1=BIOS起動, 2=ESP, 3=システムA, 4=システムB, 5=利用者データ(LUKS2)
use crate::util::*;
use koeda_common::{Disk, Settings};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;

const MAPPER: &str = "koeda-data";
const DATA: &str = "/data";
const ESP: &str = "/run/koeda-esp";
const LABEL: &str = "koeda-data";
/// システム領域1つ分。build/image.sh のROOT_MBと合わせる。
pub const SLOT_MB: u64 = 1280;
const MIN_DATA_MB: u64 = 512;

fn cmdline(key: &str) -> Option<String> {
    let line = read("/proc/cmdline")?;
    line.split_whitespace().find_map(|w| w.strip_prefix(key)?.strip_prefix('=').map(str::to_string))
}

pub fn current_slot() -> char {
    match cmdline("koeda.slot").as_deref() {
        Some("b") => 'b',
        _ => 'a',
    }
}

pub fn slot_part(slot: char) -> u32 {
    if slot == 'b' { 4 } else { 3 }
}

/// 起動元ディスクの名前(例: sda, mmcblk0)。
pub fn boot_disk() -> Res<String> {
    let uuid = cmdline("koeda.esp").ok_or("no_boot_disk")?;
    if !uuid.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        return Err("no_boot_disk".into());
    }
    let dev = fs::canonicalize(format!("/dev/disk/by-partuuid/{}", uuid.to_lowercase())).ctx("no_boot_disk")?;
    let part = dev.file_name().and_then(|n| n.to_str()).ok_or("no_boot_disk")?.to_string();
    parent_disk(&part).ok_or_else(|| "no_boot_disk".into())
}

pub fn parent_disk(part: &str) -> Option<String> {
    let p = fs::canonicalize(format!("/sys/class/block/{part}")).ok()?;
    if !p.join("partition").exists() {
        return None;
    }
    Some(p.parent()?.file_name()?.to_str()?.to_string())
}

pub fn part(disk: &str, n: u32) -> String {
    let sep = if disk.ends_with(|c: char| c.is_ascii_digit()) { "p" } else { "" };
    format!("/dev/{disk}{sep}{n}")
}

fn sys_u64(dev: &str, attr: &str) -> u64 {
    read(&format!("/sys/class/block/{dev}/{attr}")).and_then(|s| s.parse().ok()).unwrap_or(0)
}

fn size_bytes(dev: &str) -> u64 {
    sys_u64(dev.trim_start_matches("/dev/"), "size") * 512
}

pub fn removable() -> bool {
    boot_disk().is_ok_and(|d| {
        sys_u64(&d, "removable") == 1
            || fs::canonicalize(format!("/sys/class/block/{d}")).is_ok_and(|p| p.to_string_lossy().contains("/usb"))
    })
}

/// 作成が最後まで終わった保存領域があるか。
pub fn has_data() -> bool {
    boot_disk().is_ok_and(|d| {
        run("/usr/sbin/blkid", &["-p", "-s", "LABEL", "-o", "value", &part(&d, 5)], None)
            .is_ok_and(|l| l.trim() == LABEL)
    })
}

/// データ領域がマウント済みなら、保存しない利用かどうかを返す。
pub fn mounted_data() -> Option<bool> {
    read("/proc/mounts")?.lines().find_map(|l| {
        let mut f = l.split(' ').skip(1);
        (f.next()? == DATA).then(|| f.next() == Some("tmpfs"))
    })
}

fn settle() {
    let _ = run("/usr/bin/udevadm", &["settle", "--timeout=10"], None);
}

/// udevが区画を調べている間は使用中になるので、空くのを待って読み直す。
fn reread_table(disk: &str) -> Res<()> {
    let mut last = Ok(());
    for _ in 0..10 {
        settle();
        last = run("/usr/sbin/blockdev", &["--rereadpt", disk], None).map(drop);
        if last.is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    settle();
    last
}

fn wait_for(dev: &str) -> Res<()> {
    for _ in 0..50 {
        if Path::new(dev).exists() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("partition_missing".into())
}

/// 起動ディスクの末尾の空きに、予備のシステム領域とデータ領域を足す。既存の領域には触れない。
fn add_partitions(disk: &str) -> Res<()> {
    let dev = format!("/dev/{disk}");
    let (p4, p5) = (part(disk, 4), part(disk, 5));
    if Path::new(&p4).exists() && Path::new(&p5).exists() {
        return Ok(());
    }
    let p3 = part(disk, 3);
    let used = (sys_u64(p3.trim_start_matches("/dev/"), "start") * 512 + size_bytes(&p3)) >> 20;
    if (size_bytes(&dev) >> 20) < used + SLOT_MB + MIN_DATA_MB + 2 {
        return Err("disk_too_small".into());
    }
    run("/usr/sbin/sgdisk", &["-e", &dev], None)?;
    let slot = format!("4:0:+{SLOT_MB}M");
    run("/usr/sbin/sgdisk", &["-n", &slot, "-t", "4:8300", "-c", "4:koeda-b", "-n", "5:0:0", "-t", "5:8309", "-c", "5:koeda-data", &dev], None)?;
    // 使用中のディスクなので、増えた分だけカーネルに知らせる
    run("/usr/bin/partx", &["-u", &dev], None)?;
    settle();
    wait_for(&p4)?;
    wait_for(&p5)
}

pub fn create_data(pin: &str) -> Res<()> {
    if has_data() {
        return Err("already_set_up".into());
    }
    let disk = boot_disk()?;
    add_partitions(&disk)?;
    let dev = part(&disk, 5);
    // AES命令のない古いCPUでは、ソフトウェアで速いAdiantumを使う
    let aes = read("/proc/cpuinfo").is_some_and(|c| c.split_whitespace().any(|w| w == "aes"));
    let (cipher, bits) = if aes { ("aes-xts-plain64", "512") } else { ("xchacha12,aes-adiantum-plain64", "256") };
    run("/usr/sbin/cryptsetup", &[
        "luksFormat", "--batch-mode", "--type", "luks2", "--label", "koeda-incomplete",
        "--cipher", cipher, "--key-size", bits, "--pbkdf", "argon2id",
        "--pbkdf-memory", "131072", "--pbkdf-parallel", "2", "--iter-time", "3000",
        "--key-file", "-", &dev,
    ], Some(pin.as_bytes()))?;
    open(&dev, pin)?;
    let made = run("/usr/sbin/mkfs.ext4", &["-q", "-m", "1", "-L", "koeda", &format!("/dev/mapper/{MAPPER}")], None);
    if let Err(e) = made {
        let _ = run("/usr/sbin/cryptsetup", &["close", MAPPER], None);
        return Err(e);
    }
    run("/usr/sbin/cryptsetup", &["config", "--label", LABEL, &dev], None)?;
    mount_data()
}

fn open(dev: &str, pin: &str) -> Res<()> {
    let r = run("/usr/sbin/cryptsetup", &["open", "--type", "luks2", "--allow-discards", "--key-file", "-", dev, MAPPER], Some(pin.as_bytes()));
    r.map(drop).map_err(pin_error)
}

/// cryptsetupの終了コード2は「合う鍵がない」。
fn pin_error(e: String) -> String {
    if e == "command_failed:2" { "wrong_pin".into() } else { e }
}

pub fn unlock(pin: &str) -> Res<()> {
    open(&part(&boot_disk()?, 5), pin)?;
    if let Err(e) = mount_data() {
        let _ = run("/usr/bin/umount", &[DATA], None);
        let _ = run("/usr/sbin/cryptsetup", &["close", MAPPER], None);
        return Err(e);
    }
    Ok(())
}

pub fn verify_pin(pin: &str) -> Res<()> {
    let dev = part(&boot_disk()?, 5);
    run("/usr/sbin/cryptsetup", &["open", "--test-passphrase", "--key-file", "-", &dev], Some(pin.as_bytes()))
        .map(drop)
        .map_err(pin_error)
}

pub fn change_pin(old: &str, new: &str) -> Res<()> {
    verify_pin(old)?;
    let dev = part(&boot_disk()?, 5);
    // 新しい鍵は、koedadだけが読める一時ファイル(メモリ上)で渡す
    let path = "/run/koeda/newkey";
    let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path).ctx("write")?;
    let r = f.write_all(new.as_bytes()).ctx("write").and_then(|_| {
        run("/usr/sbin/cryptsetup", &[
            "luksChangeKey", "--batch-mode", "--pbkdf", "argon2id", "--pbkdf-memory", "131072",
            "--pbkdf-parallel", "2", "--iter-time", "3000", "--key-file", "-", &dev, path,
        ], Some(old.as_bytes()))
        .map(drop)
        .map_err(pin_error)
    });
    drop(f);
    let _ = fs::remove_file(path);
    r
}

fn mount_data() -> Res<()> {
    let dev = format!("/dev/mapper/{MAPPER}");
    // 終了コード1は「修復できた」
    match run("/usr/sbin/e2fsck", &["-p", &dev], None) {
        Err(e) if e != "command_failed:1" => return Err("data_damaged".into()),
        _ => {}
    }
    fs::create_dir_all(DATA).ctx("mount")?;
    run("/usr/bin/mount", &["-t", "ext4", "-o", "nosuid,nodev,noexec,noatime,discard", &dev, DATA], None)?;
    bind_dirs()?;
    if let Err(e) = disk_swap() {
        eprintln!("disk swap unavailable: {e}");
    }
    Ok(())
}

/// 保存せずに試すとき、同じ場所をメモリ上に用意する。
pub fn mount_ephemeral() -> Res<()> {
    fs::create_dir_all(DATA).ctx("mount")?;
    run("/usr/bin/mount", &["-t", "tmpfs", "-o", "nosuid,nodev,noexec,mode=0755,size=60%", "tmpfs", DATA], None)?;
    bind_dirs()
}

fn bind_dirs() -> Res<()> {
    for (name, target, owner) in [
        ("web", "/home/web", "web:web"),
        ("koeda", "/home/koeda", "koeda:koeda"),
        ("iwd", "/var/lib/iwd", "root:root"),
        ("bluetooth", "/var/lib/bluetooth", "root:root"),
    ] {
        let src = format!("{DATA}/{name}");
        run("/usr/bin/install", &["-d", "-m", "0700", &src], None)?;
        run("/usr/bin/chown", &[owner, &src], None)?;
        fs::create_dir_all(target).ctx("mount")?;
        run("/usr/bin/mount", &["--bind", &src, target], None)?;
    }
    Ok(())
}

/// 圧縮メモリがあふれたときの最後の逃げ場。暗号化した領域の中に置く。
fn disk_swap() -> Res<()> {
    let path = format!("{DATA}/swap");
    if !Path::new(&path).exists() {
        if disk_free_mb().unwrap_or(0) < 4096 {
            return Ok(());
        }
        let tmp = format!("{path}.new");
        let _ = fs::remove_file(&tmp);
        run("/usr/bin/fallocate", &["-l", "1G", &tmp], None)?;
        run("/usr/bin/chmod", &["0600", &tmp], None)?;
        run("/usr/sbin/mkswap", &[&tmp], None)?;
        fs::rename(&tmp, &path).ctx("write")?;
    }
    run("/usr/sbin/swapon", &["-p", "1", &path], None).map(drop)
}

pub fn disk_free_mb() -> Option<u64> {
    let s = nix::sys::statvfs::statvfs(DATA).ok()?;
    Some((s.blocks_available() as u64 * s.fragment_size() as u64) >> 20)
}

pub fn factory_reset(pin: &str) -> Res<()> {
    verify_pin(pin)?;
    let dev = part(&boot_disk()?, 5);
    // 鍵を消せば中身は復号できない
    run("/usr/sbin/cryptsetup", &["luksErase", "--batch-mode", &dev], None)?;
    run("/usr/sbin/cryptsetup", &["config", "--label", "koeda-erased", &dev], None).map(drop)
}

/// ESPを読み書きできる状態で開き、終わったら必ず閉じる。
/// 設定の保存、更新、起動の確定が重ならないよう、同時に1つだけ開く。
pub fn with_esp<T>(write: bool, f: impl FnOnce(&str) -> Res<T>) -> Res<T> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dev = part(&boot_disk()?, 2);
    fs::create_dir_all(ESP).ctx("mount")?;
    // syncを付けると1ブロックごとに書き、24MBのカーネルに数分かかる。各ファイルのfsyncとumountで確定させる
    let opt = if write { "rw,umask=0077,nosuid,nodev,noexec" } else { "ro,umask=0077,nosuid,nodev,noexec" };
    run("/usr/bin/mount", &["-t", "vfat", "-o", opt, &dev, ESP], None)?;
    let r = f(ESP);
    let u = run("/usr/bin/umount", &[ESP], None);
    let v = r?;
    u?;
    Ok(v)
}

pub fn load_settings() -> Settings {
    with_esp(false, |esp| fs::read(format!("{esp}/koeda/settings.json")).ctx("no_settings"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
        .filter(|s| s.validate().is_ok())
        .unwrap_or_default()
}

pub fn save_settings(s: &Settings) -> Res<()> {
    let data = serde_json::to_vec_pretty(s).ctx("write")?;
    with_esp(true, |esp| write_atomic(&format!("{esp}/koeda/settings.json"), &data))
}

// ---- GRUBの環境ブロック ----

const ENV_HEAD: &str = "# GRUB Environment Block\n";

pub fn parse_env(raw: &str) -> Vec<(String, String)> {
    raw.lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.into(), v.into()))
        .collect()
}

pub fn build_env(vars: &[(&str, &str)]) -> Vec<u8> {
    let mut s = ENV_HEAD.to_string();
    for (k, v) in vars {
        s += &format!("{k}={v}\n");
    }
    let mut b = s.into_bytes();
    b.resize(1024, b'#');
    b
}

fn write_env(esp: &str, vars: &[(&str, &str)]) -> Res<()> {
    // GRUBはブロックの位置を覚えて直接書くため、その場で上書きする
    let mut f = OpenOptions::new().write(true).create(true).truncate(false).open(format!("{esp}/koeda/grubenv")).ctx("write")?;
    f.write_all(&build_env(vars)).ctx("write")?;
    f.sync_all().ctx("write")
}

/// 次回だけ新しい側で起動を試す。失敗したら自動で元の側へ戻る。
pub fn try_slot(slot: char) -> Res<()> {
    let (cur, next) = (current_slot().to_string(), slot.to_string());
    with_esp(true, |esp| write_env(esp, &[("slot", &cur), ("next", &next), ("tries", "1")]))
}

/// ブラウザを出せるところまで来たので、今の側を正式にする。
pub fn confirm_slot() -> Res<()> {
    let cur = current_slot().to_string();
    let env = with_esp(false, |esp| fs::read_to_string(format!("{esp}/koeda/grubenv")).ctx("read"))?;
    let vars = parse_env(&env);
    let get = |k: &str| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str()).unwrap_or("");
    if get("slot") == cur {
        return Ok(());
    }
    with_esp(true, |esp| write_env(esp, &[("slot", &cur), ("next", ""), ("tries", "0")]))
}

// ---- 内蔵ストレージへの導入 ----

pub fn install_targets() -> Res<Vec<Disk>> {
    let boot = boot_disk()?;
    let mut out = vec![];
    for e in fs::read_dir("/sys/block").ctx("list_disks")?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let skip = ["loop", "zram", "dm-", "sr", "ram", "md", "fd", "nbd"].iter().any(|p| name.starts_with(p))
            || name.contains("boot")
            || name.contains("rpmb");
        if skip || name == boot || sys_u64(&name, "ro") == 1 {
            continue;
        }
        let size_mb = size_bytes(&name) >> 20;
        if size_mb < 257 + 2 * SLOT_MB + MIN_DATA_MB + 8 {
            continue;
        }
        let model = read(&format!("/sys/block/{name}/device/model"))
            .or_else(|| read(&format!("/sys/block/{name}/device/name")))
            .unwrap_or_default();
        out.push(Disk { name, model, size_mb });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

pub fn copy_hashed(src: &mut impl Read, dst: &mut impl Write, len: u64, mut progress: impl FnMut(u64)) -> Res<String> {
    let mut buf = vec![0u8; 1 << 20];
    let mut hash = Sha256::new();
    let mut left = len;
    while left > 0 {
        let want = left.min(buf.len() as u64) as usize;
        let n = src.read(&mut buf[..want]).ctx("read")?;
        if n == 0 {
            return Err("short_read".into());
        }
        hash.update(&buf[..n]);
        dst.write_all(&buf[..n]).ctx("write")?;
        left -= n as u64;
        progress(len - left);
    }
    Ok(hex(&hash.finalize()))
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// ページキャッシュに残さずに書くための、同期しながらの書き込み先。
pub struct SyncedDevice(File, u64);
impl SyncedDevice {
    pub fn open(path: &str) -> Res<Self> {
        Ok(Self(OpenOptions::new().read(true).write(true).open(path).ctx("open_disk")?, 0))
    }
    pub fn finish(self) -> Res<()> {
        self.0.sync_all().ctx("write")
    }
}
impl Write for SyncedDevice {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        let n = self.0.write(b)?;
        self.1 += n as u64;
        if self.1 >= 32 << 20 {
            self.0.sync_data()?;
            self.1 = 0;
        }
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// 選んだディスクを消して、今のシステムを写す。データは写さない。
pub fn install(target: &str, mut progress: impl FnMut(u8)) -> Res<()> {
    if !install_targets()?.iter().any(|d| d.name == target) {
        return Err("bad_target".into());
    }
    let src = boot_disk()?;
    let mounts = read("/proc/mounts").unwrap_or_default();
    for l in mounts.lines() {
        let dev = l.split(' ').next().unwrap_or("");
        if let Some(p) = dev.strip_prefix("/dev/") {
            if parent_disk(p).as_deref() == Some(target) {
                run("/usr/bin/umount", &[dev], None)?;
            }
        }
    }
    let (from, to) = (format!("/dev/{src}"), format!("/dev/{target}"));
    let slot = current_slot();
    let start = |n: u32| sys_u64(part(&src, n).trim_start_matches("/dev/"), "start") * 512;
    let root_start = start(3);
    let root_len = size_bytes(&part(&src, 3));
    if root_start == 0 || root_len == 0 {
        return Err("no_boot_disk".into());
    }
    let total = root_start + root_len;

    let mut input = File::open(&from).ctx("open_disk")?;
    let mut out = SyncedDevice::open(&to)?;
    copy_hashed(&mut input, &mut out, root_start, |n| progress((n * 90 / total) as u8))?;
    input.seek(SeekFrom::Start(start(slot_part(slot)))).ctx("read")?;
    let want = copy_hashed(&mut input, &mut out, root_len, |n| progress(((root_start + n) * 90 / total) as u8))?;
    out.finish()?;

    // 書いた内容を読み直して確かめる
    let mut check = File::open(&to).ctx("open_disk")?;
    nix::fcntl::posix_fadvise(&check, root_start as i64, root_len as i64, nix::fcntl::PosixFadviseAdvice::POSIX_FADV_DONTNEED).ctx("read")?;
    check.seek(SeekFrom::Start(root_start)).ctx("read")?;
    let got = copy_hashed(&mut check, &mut std::io::sink(), root_len, |n| progress((90 + n * 8 / root_len) as u8))?;
    if got != want {
        return Err("verify_failed".into());
    }
    drop(check);

    // 写した表から4と5を外し、識別子を新しくする(USBと内蔵を同時に挿しても混ざらないように)
    let table = read(&format!("/sys/block/{src}/{}/partition", part(&src, 4).trim_start_matches("/dev/"))).is_some();
    let mut args = vec!["-e"];
    if table {
        args.extend(["-d", "4", "-d", "5"]);
    }
    args.extend(["-G", &to]);
    run("/usr/sbin/sgdisk", &args, None)?;
    reread_table(&to)?;
    let esp = part(target, 2);
    wait_for(&esp)?;

    let mnt = "/run/koeda-target";
    fs::create_dir_all(mnt).ctx("mount")?;
    run("/usr/bin/mount", &["-t", "vfat", "-o", "rw,umask=0077", &esp, mnt], None)?;
    let r = (|| {
        if slot == 'b' {
            for f in ["vmlinuz", "initrd.img"] {
                fs::copy(format!("{mnt}/koeda/b/{f}"), format!("{mnt}/koeda/a/{f}")).ctx("write")?;
            }
        }
        write_env(mnt, &[("slot", "a"), ("next", ""), ("tries", "0")])
    })();
    let u = run("/usr/bin/umount", &[mnt], None);
    r?;
    u?;
    progress(100);
    Ok(())
}

// ---- USBメモリ ----

/// udevから呼ばれる。実行ファイルやデバイスファイルは無効にしてマウントする。
pub fn usb_mount(name: &str) -> Res<()> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err("bad_name".into());
    }
    if let (Ok(boot), Some(parent)) = (boot_disk(), parent_disk(name)) {
        if boot == parent {
            return Ok(());
        }
    }
    let dev = format!("/dev/{name}");
    let fstype = run("/usr/sbin/blkid", &["-p", "-s", "TYPE", "-o", "value", &dev], None)?;
    let ids = |u: &str| nix::unistd::User::from_name(u).ok().flatten().map(|u| (u.uid, u.gid)).ok_or("no_user".to_string());
    let (uid, gid) = ids("web")?;
    let own = format!("nosuid,nodev,noexec,noatime,uid={uid},gid={gid},umask=0077");
    let (kind, opts) = match fstype.trim() {
        "vfat" => ("vfat", format!("{own},flush,utf8=1")),
        "exfat" => ("exfat", own),
        "ntfs" => ("ntfs3", own),
        other => {
            eprintln!("unsupported usb filesystem: {other}");
            return Err("unsupported_fs".into());
        }
    };
    let dir = format!("/media/{name}");
    fs::create_dir_all(&dir).ctx("mount")?;
    run("/usr/bin/mount", &["-t", kind, "-o", &opts, &dev, &dir], None).map(drop)
}

fn usb_mounts() -> Vec<String> {
    read("/proc/mounts")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split(' ').nth(1))
        .filter(|m| m.starts_with("/media/"))
        .map(str::to_string)
        .collect()
}

pub fn usb_present() -> bool {
    !usb_mounts().is_empty()
}

pub fn usb_eject() -> Res<()> {
    for m in usb_mounts() {
        run("/usr/bin/umount", &[&m], None).map_err(|_| "usb_busy".to_string())?;
        let _ = fs::remove_dir(&m);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partition_names() {
        assert_eq!(part("sda", 3), "/dev/sda3");
        assert_eq!(part("mmcblk0", 3), "/dev/mmcblk0p3");
        assert_eq!(part("nvme0n1", 5), "/dev/nvme0n1p5");
    }

    #[test]
    fn grubenv_roundtrip() {
        let b = build_env(&[("slot", "a"), ("next", "b"), ("tries", "1")]);
        assert_eq!(b.len(), 1024);
        let v = parse_env(std::str::from_utf8(&b).unwrap());
        assert_eq!(v, [("slot", "a"), ("next", "b"), ("tries", "1")].map(|(a, b)| (a.to_string(), b.to_string())));
    }

    #[test]
    fn copy_detects_truncation() {
        let mut out = vec![];
        assert_eq!(copy_hashed(&mut &b"abc"[..], &mut out, 5, |_| ()).unwrap_err(), "short_read");
        let h = copy_hashed(&mut &b"abcdef"[..], &mut vec![], 3, |_| ()).unwrap();
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
