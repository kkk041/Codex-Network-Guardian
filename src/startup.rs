use crate::win;
use semver::Version;
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    thread::sleep,
    time::{Duration, Instant},
};
use uuid::Uuid;
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_FLAG_DELETE_ON_CLOSE, FILE_SHARE_READ},
    UI::WindowsAndMessaging::*,
};

mod legacy;
const VERSION: &str = env!("CARGO_PKG_VERSION");
const HANDOFF_WAIT: Duration = Duration::from_secs(12);

pub struct Instance {
    pub inbox: PathBuf,
    // Drop the temporary version marker before releasing the shared lock.
    _marker: File,
    _lock: File,
}

enum Launch {
    Start(Instance),
    Existing,
    Conflict(Option<Version>),
}

// A unique inbox belongs to this lock acquisition only. Both files disappear
// on handle close, even after a crash or a cancelled/timed-out handoff.
fn publish(path: &Path, version: &Version, nonce: Uuid) -> io::Result<File> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)?;
    write!(file, "{version} {nonce}")?;
    Ok(file)
}

fn read_message(path: &Path) -> Option<(Version, Uuid)> {
    let mut data = String::new();
    File::open(path)
        .ok()?
        .take(256)
        .read_to_string(&mut data)
        .ok()?;
    let (version, nonce) = data.split_once(' ')?;
    Some((version.parse().ok()?, nonce.parse().ok()?))
}

pub fn upgrade_requested(inbox: &Path, last: &mut Option<Uuid>) -> bool {
    let Some((version, id)) = read_message(inbox) else {
        return false;
    };
    if *last == Some(id)
        || !version
            .cmp_precedence(&Version::parse(VERSION).unwrap())
            .is_gt()
    {
        return false;
    }
    // A failed proxy restore must not turn one request into a retry loop.
    *last = Some(id);
    true
}

fn try_start(dir: &Path, silent: bool, version: &Version, wait: Duration) -> io::Result<Launch> {
    let marker = dir.join("instance.version");
    let start = Instant::now();
    let mut deadline = None;
    let mut _pending_request = None;
    loop {
        if let Some(lock) = win::instance(dir)? {
            let nonce = Uuid::new_v4();
            return Ok(Launch::Start(Instance {
                inbox: dir.join(format!("upgrade-{nonce}")),
                _marker: publish(&marker, version, nonce)?,
                _lock: lock,
            }));
        }
        let running = read_message(&marker);
        // Give a simultaneous launch time to publish, or the short-lived
        // crash-recovery helper time to finish restoring the proxy.
        if running.is_none() && start.elapsed() < Duration::from_millis(450) {
            sleep(Duration::from_millis(50));
            continue;
        }
        if silent {
            return Ok(Launch::Existing);
        }
        if let Some((ref other, _)) = running {
            if !version.cmp_precedence(other).is_gt() {
                File::create(dir.join("show"))?;
                return Ok(Launch::Existing);
            }
        }
        if let Some(until) = deadline {
            if Instant::now() >= until {
                return Ok(Launch::Conflict(running.map(|(v, _)| v)));
            }
        } else {
            match running {
                Some((_, nonce)) => {
                    let inbox = dir.join(format!("upgrade-{nonce}"));
                    match publish(&inbox, version, Uuid::new_v4()) {
                        Ok(file) => _pending_request = Some(file),
                        // Another double-click may already have requested exit.
                        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                        Err(e) => return Err(e),
                    }
                }
                None if legacy::request_exit(dir).is_none() => {
                    // Recheck the lock once more if its owner exited during lookup.
                    deadline = Some(Instant::now());
                    continue;
                }
                None => {}
            }
            deadline = Some(Instant::now() + wait);
        }
        sleep(Duration::from_millis(100));
    }
}

fn dialog(text: &str, style: MESSAGEBOX_STYLE) -> i32 {
    let title = format!("Codex Network Guardian v{VERSION}\0");
    let title: Vec<_> = title.encode_utf16().collect();
    let text: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            style | MB_SETFOREGROUND | MB_TOPMOST,
        )
    }
}

pub fn error(text: &str) {
    dialog(text, MB_OK | MB_ICONERROR);
}

pub fn enter(silent: bool) -> Option<Instance> {
    if std::env::var_os("LOCALAPPDATA").is_none_or(|s| s.is_empty()) {
        error("找不到 Windows 的本地应用数据文件夹。请重新登录 Windows 后再打开 Guardian。");
        return None;
    }
    let dir = win::root();
    let version = Version::parse(VERSION).unwrap();
    // Earlier releases could be carrying every application's traffic. Do not
    // send an exit request while their proxy is in use without explicit consent.
    if !silent && dir.join("restore.dat").exists() && win::Original::read().is_ok_and(|p| p.owned())
        && read_message(&dir.join("instance.version")).is_none_or(|(v,_)| v < version)
        && dialog("旧版 Guardian 还在管理网络。升级会换回原来的网络，正在进行的对话或下载可能中断。新版只优化 Codex，需要重新开启优化。\n\n现在升级吗？选「否」可继续使用旧版。", MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING) != IDYES {
        return None;
    }
    loop {
        let text = match try_start(&dir, silent, &version, HANDOFF_WAIT) {
            Ok(Launch::Start(instance)) => return Some(instance),
            Ok(Launch::Existing) => return None,
            Ok(Launch::Conflict(running)) => {
                let version = running.map(|v| format!(" v{v}")).unwrap_or_default();
                format!(
                    "Guardian{version} 还在运行，没能自动切换到 v{VERSION}。为保护网络设置，程序没有强制退出。\n\n\
                     1. 在任务栏时钟旁找到 Guardian 图标。看不到时，点向上的小箭头。\n\
                     2. 右键图标，选「换回原网络并退出」或「恢复代理并退出」。\n\
                     3. 等图标消失后，点下面的「重试」。\n\n\
                     隐藏浮窗不算退出。点「取消」可停止这次启动。"
                )
            }
            Err(e) => format!(
                "无法读写 Guardian 的启动文件。请检查文件夹权限和剩余空间，然后点「重试」。\n\n{}\n{e}",
                dir.display()
            ),
        };
        if dialog(&text, MB_RETRYCANCEL | MB_ICONINFORMATION) != IDRETRY {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder() -> std::path::PathBuf {
        std::env::temp_dir().join(format!("guardian-test-{}", uuid::Uuid::new_v4()))
    }

    #[test]
    fn same_version_wakes_only_on_manual_launch() {
        let dir = folder();
        let current = Version::parse(VERSION).unwrap();
        let Launch::Start(first) = try_start(&dir, false, &current, HANDOFF_WAIT).unwrap() else {
            panic!("first launch did not acquire the lock");
        };
        assert_eq!(
            read_message(&dir.join("instance.version")).unwrap().0,
            current
        );
        assert!(matches!(
            try_start(&dir, true, &current, HANDOFF_WAIT),
            Ok(Launch::Existing)
        ));
        assert!(!dir.join("show").exists());
        assert!(matches!(
            try_start(&dir, false, &current, HANDOFF_WAIT),
            Ok(Launch::Existing)
        ));
        assert!(dir.join("show").is_file());
        drop(first);
        assert!(!dir.join("instance.version").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    fn start(dir: &Path, version: &Version) -> Instance {
        let Launch::Start(instance) = try_start(dir, false, version, HANDOFF_WAIT).unwrap() else {
            panic!("expected a new instance");
        };
        instance
    }

    #[test]
    fn higher_version_waits_for_orderly_exit_and_uses_a_new_inbox() {
        let dir = folder();
        let old = start(&dir, &Version::parse(VERSION).unwrap());
        let inbox = old.inbox.clone();
        let next = Version::new(10, 0, 0);
        let worker = std::thread::spawn(move || {
            let start = Instant::now();
            let mut last = None;
            while !upgrade_requested(&old.inbox, &mut last) {
                assert!(start.elapsed() < Duration::from_secs(4));
                sleep(Duration::from_millis(10));
            }
            assert!(!upgrade_requested(&old.inbox, &mut last));
            drop(old);
        });
        let replacement = start(&dir, &next);
        worker.join().unwrap();
        assert_ne!(replacement.inbox, inbox);
        assert!(!inbox.exists());
        assert_eq!(read_message(&dir.join("instance.version")).unwrap().0, next);
        drop(replacement);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn autostart_and_downgrade_never_request_exit() {
        let dir = folder();
        let first = start(&dir, &Version::new(0, 10, 0));
        let newer = Version::new(1, 0, 0);
        let older = Version::new(0, 9, 0);
        assert!(matches!(
            try_start(&dir, true, &newer, HANDOFF_WAIT),
            Ok(Launch::Existing)
        ));
        assert!(!dir.join("show").exists());
        assert!(matches!(
            try_start(&dir, false, &older, HANDOFF_WAIT),
            Ok(Launch::Existing)
        ));
        assert!(dir.join("show").exists());
        assert!(!first.inbox.exists());
        drop(first);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn timeout_withdraws_request_and_leaves_original_lock_in_place() {
        let dir = folder();
        let current = Version::parse(VERSION).unwrap();
        let first = start(&dir, &current);
        assert!(matches!(
            try_start(&dir, false, &Version::new(10, 0, 0), Duration::ZERO),
            Ok(Launch::Conflict(Some(v))) if v == current
        ));
        assert!(!first.inbox.exists());
        assert!(win::instance(&dir).unwrap().is_none());
        drop(first);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ignore_invalid_old_or_duplicate_requests_but_accept_a_retry() {
        let dir = folder();
        let current = Version::parse(VERSION).unwrap();
        let first = start(&dir, &current);
        let mut last = None;
        fs::write(&first.inbox, "invalid").unwrap();
        assert!(!upgrade_requested(&first.inbox, &mut last));
        fs::remove_file(&first.inbox).unwrap();
        for v in [Version::new(0, 0, 1), current] {
            let _request = publish(&first.inbox, &v, Uuid::new_v4()).unwrap();
            assert!(!upgrade_requested(&first.inbox, &mut last));
        }
        for _ in 0..2 {
            let _request = publish(&first.inbox, &Version::new(10, 0, 0), Uuid::new_v4()).unwrap();
            assert!(upgrade_requested(&first.inbox, &mut last));
            assert!(!upgrade_requested(&first.inbox, &mut last));
        }
        drop(first);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unknown_owner_prompts_and_retry_can_start_after_exit() {
        let dir = folder();
        let current = Version::parse(VERSION).unwrap();
        let legacy = win::instance(&dir).unwrap().unwrap();
        assert!(matches!(
            try_start(&dir, false, &current, HANDOFF_WAIT),
            Ok(Launch::Conflict(None))
        ));
        assert!(!dir.join("show").exists());
        drop(legacy);
        assert!(matches!(
            try_start(&dir, false, &current, HANDOFF_WAIT),
            Ok(Launch::Start(_))
        ));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lock_path_errors_are_not_duplicate_launches() {
        let dir = folder();
        fs::create_dir_all(dir.join("instance.lock")).unwrap();
        assert!(try_start(&dir, false, &Version::parse(VERSION).unwrap(), HANDOFF_WAIT).is_err());
        assert!(!dir.join("show").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
