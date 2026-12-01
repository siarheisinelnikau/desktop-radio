use super::{ACTIVATE, Instance, handle_activation, own_event, reply_name, wide};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{OpenEventW, SYNCHRONIZATION_SYNCHRONIZE},
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW,
        RegisterClassW, WNDCLASSW, WS_POPUP,
    },
};

struct TestProcess(Child);

impl Drop for TestProcess {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl TestProcess {
    fn launch(folder: &Path, mode: &str) -> Self {
        Self(
            Command::new(env::current_exe().unwrap())
                .args(["--ignored", "--exact", "instance::tests::child"])
                .env("DESKTOP_RADIO_TEST_FOLDER", folder)
                .env("DESKTOP_RADIO_TEST_MODE", mode)
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }

    fn marker(&self, folder: &Path, status: &str) -> PathBuf {
        folder.join(format!("{}-{status}", self.0.id()))
    }

    fn wait(&mut self) -> ExitStatus {
        let mut status = None;
        await_condition("child to exit", || {
            status = self.0.try_wait().unwrap();
            status.is_some()
        });
        status.unwrap()
    }

    fn is_waiting_for_activation(&self) -> bool {
        let name = wide(&reply_name(self.0.id()));
        // SAFETY: name is NUL-terminated and the handle is closed immediately.
        own_event(unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, 0, name.as_ptr()) }).is_ok()
    }
}

fn await_condition(label: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !condition() {
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn only_one_primary_and_activation_survives_startup_and_shutdown() {
    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let folder = env::temp_dir().join(format!("desktop-radio-{}-{unique}", std::process::id()));
    fs::create_dir(&folder).unwrap();
    let mut decoy = TestProcess::launch(&folder, "decoy");
    await_condition("the unrelated window of the same class", || {
        decoy.marker(&folder, "window").exists()
    });
    let mut first = TestProcess::launch(&folder, "auto");
    let mut second = TestProcess::launch(&folder, "auto");
    fs::write(folder.join("start"), []).unwrap();
    await_condition("either child to win the mutex", || {
        first.marker(&folder, "claimed").exists() || second.marker(&folder, "claimed").exists()
    });
    let (owner, duplicate) = if first.marker(&folder, "claimed").exists() {
        (&mut first, &mut second)
    } else {
        (&mut second, &mut first)
    };
    assert!(duplicate.wait().success());
    assert!(!duplicate.marker(&folder, "claimed").exists());
    assert!(owner.0.try_wait().unwrap().is_none());

    let mut startup = TestProcess::launch(&folder, "manual");
    await_condition("a manual launch during startup", || {
        startup.is_waiting_for_activation()
    });
    fs::write(owner.marker(&folder, "ready"), []).unwrap();
    assert!(startup.wait().success());
    assert!(owner.marker(&folder, "activated").exists());
    fs::remove_file(owner.marker(&folder, "activated")).unwrap();
    assert!(TestProcess::launch(&folder, "manual").wait().success());
    assert!(owner.marker(&folder, "activated").exists());

    fs::write(owner.marker(&folder, "close"), []).unwrap();
    await_condition("the first window to close", || {
        owner.marker(&folder, "closed").exists()
    });
    let mut next = TestProcess::launch(&folder, "manual");
    await_condition("a manual launch during shutdown", || {
        next.is_waiting_for_activation()
    });
    fs::write(owner.marker(&folder, "exit"), []).unwrap();
    assert!(owner.wait().success());
    await_condition("a replacement primary after normal shutdown", || {
        next.marker(&folder, "claimed").exists()
    });

    next.0.kill().unwrap();
    assert!(!next.wait().success());
    let mut fresh = TestProcess::launch(&folder, "auto");
    await_condition("a fresh primary after abrupt termination", || {
        fresh.marker(&folder, "claimed").exists()
    });
    for status in ["ready", "close", "exit"] {
        fs::write(fresh.marker(&folder, status), []).unwrap();
    }
    assert!(fresh.wait().success());
    fs::write(decoy.marker(&folder, "exit"), []).unwrap();
    assert!(decoy.wait().success());
    for entry in fs::read_dir(&folder).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    fs::remove_dir(folder).unwrap();
}

#[test]
#[ignore = "subprocess fixture"]
fn child() -> anyhow::Result<()> {
    let Some(folder) = env::var_os("DESKTOP_RADIO_TEST_FOLDER").map(PathBuf::from) else {
        return Ok(());
    };
    let class = format!(
        "DesktopRadio.Test.{}",
        folder.file_name().unwrap().display()
    );
    let marker = |status| folder.join(format!("{}-{status}", std::process::id()));
    let mode = env::var("DESKTOP_RADIO_TEST_MODE")?;
    if mode == "decoy" {
        let window = fixture_window(&wide(&class));
        fs::write(marker("window"), [])?;
        await_condition("permission to close the unrelated window", || {
            marker("exit").exists()
        });
        // SAFETY: the fixture HWND belongs to this thread.
        unsafe { DestroyWindow(window) };
        return Ok(());
    }
    await_condition("the shared cold-launch signal", || {
        folder.join("start").exists()
    });
    let Some(instance) =
        Instance::acquire_named(mode == "auto", &format!(r"Local\{class}"), &class)?
    else {
        return Ok(());
    };
    let window = fixture_window(&wide(&class));
    fs::write(marker("claimed"), [])?;
    await_condition("permission to acknowledge activation", || {
        marker("ready").exists()
    });
    instance.mark_ready()?;
    await_condition("permission to close the test window", || {
        let mut message = MSG::default();
        // SAFETY: this test thread owns window and message is valid output storage.
        if unsafe { PeekMessageW(&mut message, window, ACTIVATE, ACTIVATE, PM_REMOVE) } != 0 {
            handle_activation(message.wParam, || {
                fs::write(marker("activated"), []).unwrap();
            });
        }
        marker("close").exists()
    });
    // SAFETY: this test thread owns the live test window.
    unsafe { DestroyWindow(window) };
    fs::write(marker("closed"), [])?;
    await_condition("permission to release the primary mutex", || {
        marker("exit").exists()
    });
    Ok(())
}

fn fixture_window(class: &[u16]) -> HWND {
    // SAFETY: class is NUL-terminated and remains alive for class registration and
    // window creation. This process creates a hidden window for its own test.
    unsafe {
        let module = GetModuleHandleW(null());
        assert_ne!(
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(DefWindowProcW),
                hInstance: module,
                lpszClassName: class.as_ptr(),
                ..Default::default()
            }),
            0
        );
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        assert!(!window.is_null());
        window
    }
}
