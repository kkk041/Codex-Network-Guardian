//! The first three portable builds only understood "show". Use the existing
//! tray Exit command, and only for the exact executables we shipped.
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{FILETIME, WAIT_TIMEOUT},
    System::{RestartManager::*, Threading::*},
    UI::WindowsAndMessaging::*,
};

fn lock_user(dir: &Path) -> Option<RM_UNIQUE_PROCESS> {
    let path: Vec<_> = dir
        .join("instance.lock")
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let mut session = 0;
    let mut key = [0; CCH_RM_SESSION_KEY as usize + 1];
    let mut info = RM_PROCESS_INFO::default();
    let (mut needed, mut count, mut reasons) = (0, 1, 0);
    // Only query the file's users. Never ask Restart Manager to close anything.
    unsafe {
        if RmStartSession(&mut session, 0, key.as_mut_ptr()) != 0 {
            return None;
        }
        let unique = RmRegisterResources(session, 1, &path.as_ptr(), 0, null(), 0, null()) == 0
            && RmGetList(session, &mut needed, &mut count, &mut info, &mut reasons) == 0
            && count == 1;
        RmEndSession(session);
        unique.then_some(info.Process)
    }
}

fn exit_command(file: &Path) -> Option<usize> {
    let mut exe = File::open(file).ok()?;
    // muda 0.22.3 assigns IDs from 1000, including the separator. v0.3.0
    // inserted Help before it. Never infer an ID from a name or version alone.
    let (digest, id) = match exe.metadata().ok()?.len() {
        11_483_136 => (
            "bbfee7c5a4b636cb2a1c71008ee0c76626130f4166281c306a43aa5dfdb9bc75",
            1003,
        ),
        11_874_816 => (
            "a2bf878507ff49a6d33ccfbbd53e1cd483818e2b28e80ddc90347e9fbd663069",
            1003,
        ),
        12_055_552 => (
            "f6b4129fcc99443f8cc8dd9b492fc92f2f71fe37a6ab4a04c3db07da4efffeb1",
            1004,
        ),
        _ => return None,
    };
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let n = exe.read(&mut buffer).ok()?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    let actual: String = hash
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    (actual == digest).then_some(id)
}

pub(super) fn request_exit(dir: &Path) -> Option<()> {
    let owner = lock_user(dir)?;
    let pid = owner.dwProcessId;
    if pid == std::process::id() {
        return None;
    }
    unsafe {
        let h = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        if h.is_null() {
            return None;
        }
        let process = OwnedHandle::from_raw_handle(h);
        let mut times = [FILETIME::default(); 4];
        if GetProcessTimes(
            h,
            &mut times[0],
            &mut times[1],
            &mut times[2],
            &mut times[3],
        ) == 0
            || times[0].dwHighDateTime != owner.ProcessStartTime.dwHighDateTime
            || times[0].dwLowDateTime != owner.ProcessStartTime.dwLowDateTime
        {
            return None;
        }
        let mut path = vec![0; 32768];
        let mut size = path.len() as u32;
        if QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut size) == 0 {
            return None;
        }
        let id = exit_command(Path::new(&OsString::from_wide(&path[..size as usize])))?;
        let class = windows_sys::w!("tray_icon_app");
        let mut window = null_mut();
        loop {
            window = FindWindowExW(null_mut(), window, class, null());
            if window.is_null() {
                return None;
            }
            let mut window_pid = 0;
            GetWindowThreadProcessId(window, &mut window_pid);
            if window_pid == pid && WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_TIMEOUT
            {
                return (SendMessageTimeoutW(
                    window,
                    WM_COMMAND,
                    id,
                    0,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    1500,
                    null_mut(),
                ) != 0)
                    .then_some(());
            }
        }
    }
}
