use crate::http::wide;
use anyhow::{Context, Result, bail};
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HANDLE, WAIT_OBJECT_0},
    System::Threading::{
        CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, OpenEventW, SYNCHRONIZATION_SYNCHRONIZE,
        SetEvent, WaitForSingleObject,
    },
    UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, FindWindowExW, GetWindowThreadProcessId, PostMessageW, WM_APP,
    },
};

pub const WINDOW_CLASS: &str = "DesktopRadio.TrayWindow";
pub const ACTIVATE: u32 = WM_APP + 3;
const MUTEX_NAME: &str = r"Local\DesktopRadio.Rust";
const RETRY_MS: u32 = 50;
// Wait only in the secondary while the primary creates or destroys its window.
const LAUNCH_TIMEOUT: Duration = Duration::from_secs(5);

pub struct Instance {
    // Drop the mutex first. Keep protocol discovery intact until a new
    // launcher can acquire the mutex itself.
    _mutex: OwnedHandle,
    ready: OwnedHandle,
    _protocol: OwnedHandle,
}

impl Instance {
    pub fn acquire(autostart: bool) -> Result<Option<Self>> {
        Self::acquire_named(autostart, MUTEX_NAME, WINDOW_CLASS)
    }

    fn acquire_named(autostart: bool, mutex: &str, window_class: &str) -> Result<Option<Self>> {
        let deadline = Instant::now() + LAUNCH_TIMEOUT;
        let pid = std::process::id();
        let protocol = format!("{mutex}.Activation");
        if let Some(instance) = Self::try_claim(pid, mutex, &protocol)? {
            return Ok(Some(instance));
        }
        if autostart {
            return Ok(None);
        }

        let reply = create_event(&reply_name(pid))?;
        let mut require_ack = false;
        loop {
            if is_signaled(&reply, 0) {
                return Ok(None);
            }
            if let Some(instance) = Self::try_claim(pid, mutex, &protocol)? {
                return Ok(Some(instance));
            }
            // A modern primary advertises itself before creating windows.
            // Once detected, never fall back to another window during teardown.
            require_ack |= find_event(&protocol, SYNCHRONIZATION_SYNCHRONIZE)?.is_some();
            if request_activation(pid, &reply, window_class, require_ack)? {
                return Ok(None);
            }
            if Instant::now() >= deadline {
                bail!("Desktop Radio could not open the existing player");
            }
            thread::sleep(Duration::from_millis(u64::from(RETRY_MS)));
        }
    }

    fn try_claim(pid: u32, name: &str, protocol: &str) -> Result<Option<Self>> {
        let Some(mutex) = claim_primary(name)? else {
            return Ok(None);
        };
        let ready = create_event(&ready_name(pid))?;
        Ok(Some(Self {
            _mutex: mutex,
            ready,
            _protocol: create_event(protocol)?,
        }))
    }

    pub fn mark_ready(&self) -> Result<()> {
        signal(&self.ready).context("Mark the Desktop Radio window ready")
    }
}

fn claim_primary(name: &str) -> Result<Option<OwnedHandle>> {
    // Keep the 0.3.0 mutex convention: ownership is the lifetime of the first handle.
    // A competing handle must be closed before waiting so it cannot pin a dead owner.
    let name = wide(name);
    // SAFETY: name is NUL-terminated and the handle is not inheritable.
    let (handle, error) = unsafe {
        let handle = CreateMutexW(null(), 0, name.as_ptr());
        (handle, GetLastError())
    };
    if handle.is_null() {
        return Err(io::Error::from_raw_os_error(error as i32))
            .context("Create the Desktop Radio instance mutex");
    }
    // SAFETY: CreateMutexW returned a new handle owned by this process.
    let mutex = unsafe { OwnedHandle::from_raw_handle(handle) };
    Ok((error != ERROR_ALREADY_EXISTS).then_some(mutex))
}

fn ready_name(pid: u32) -> String {
    format!(r"Local\DesktopRadio.Activation.Ready.{pid}")
}

fn reply_name(pid: u32) -> String {
    format!(r"Local\DesktopRadio.Activation.Reply.{pid}")
}

fn create_event(name: &str) -> Result<OwnedHandle> {
    let name = wide(name);
    // SAFETY: name is NUL-terminated and the handle is not inheritable.
    let handle = unsafe { CreateEventW(null(), 1, 0, name.as_ptr()) };
    own_event(handle).context("Create a Desktop Radio activation event")
}

fn own_event(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: successful CreateEventW and OpenEventW calls return owned handles.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn find_event(name: &str, access: u32) -> Result<Option<OwnedHandle>> {
    let name = wide(name);
    // SAFETY: name is NUL-terminated and the handle is not inheritable.
    match own_event(unsafe { OpenEventW(access, 0, name.as_ptr()) }) {
        Ok(event) => Ok(Some(event)),
        Err(error) if error.raw_os_error() == Some(ERROR_FILE_NOT_FOUND as i32) => Ok(None),
        Err(error) => Err(error).context("Open a Desktop Radio activation event"),
    }
}

fn is_signaled(event: &OwnedHandle, milliseconds: u32) -> bool {
    // SAFETY: event remains open for the duration of this wait.
    unsafe { WaitForSingleObject(event.as_raw_handle(), milliseconds) == WAIT_OBJECT_0 }
}

fn signal(event: &OwnedHandle) -> io::Result<()> {
    // SAFETY: event remains open for the duration of this call.
    if unsafe { SetEvent(event.as_raw_handle()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn request_activation(
    sender: u32,
    reply: &OwnedHandle,
    window_class: &str,
    require_ack: bool,
) -> Result<bool> {
    let class = wide(window_class);
    let mut window = null_mut();
    loop {
        // SAFETY: class is NUL-terminated. Win32 validates the previous HWND.
        window = unsafe { FindWindowExW(null_mut(), window, class.as_ptr(), null()) };
        if window.is_null() {
            return Ok(false);
        }
        let mut pid = 0;
        // SAFETY: pid is a valid output pointer. Win32 validates the HWND.
        unsafe { GetWindowThreadProcessId(window, &mut pid) };
        if pid == 0 {
            continue;
        }
        let ready = find_event(&ready_name(pid), SYNCHRONIZATION_SYNCHRONIZE)?;
        if require_ack && ready.is_none() {
            continue;
        }
        if ready.as_ref().is_some_and(|event| !is_signaled(event, 0)) {
            return Ok(false);
        }
        // SAFETY: the message carries a process ID, and Win32 validates the HWND.
        // Foreground permission is best-effort under Windows rules.
        let sent = unsafe {
            AllowSetForegroundWindow(pid);
            PostMessageW(window, ACTIVATE, sender as usize, 0) != 0
        };
        if sent {
            return Ok(ready.is_none() || is_signaled(reply, RETRY_MS));
        }
    }
}

pub fn handle_activation(sender: usize, show_player: impl FnOnce()) {
    let Ok(pid) = u32::try_from(sender) else {
        return;
    };
    if pid == 0 {
        show_player(); // Activation sent by version 0.3.0.
        return;
    }
    if let Ok(Some(reply)) = find_event(
        &reply_name(pid),
        EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
    ) && !is_signaled(&reply, 0)
    {
        show_player();
        let _ = signal(&reply);
    }
}

#[cfg(test)]
mod tests;
