use super::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufWriter, Write};

const MAX_RECORDING_BYTES: usize = 256 * 1024 * 1024;
const MAX_RECORDING_FRAMES: usize = 120;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Scenario {
    page: Option<String>,
    menu: bool,
    settle: bool,
    reduced_motion: bool,
    skip: Option<Skip>,
    record: Option<RecordedOpening>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Skip {
    Escape,
    Click,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum RecordedOpening {
    Launch,
    Tray,
}

pub(super) struct OpeningProbe {
    scenario: Scenario,
    page: Page,
    phase: usize,
    choose_menu_open: bool,
    samples: Vec<Value>,
    callbacks: Vec<Value>,
    recording: Option<Recording>,
}

impl OpeningProbe {
    pub(super) fn load(path: &Path) -> Result<Self> {
        let scenario: Scenario = serde_json::from_slice(&std::fs::read(path)?)?;
        let page = Page::parse(scenario.page.as_deref().unwrap_or("player"))
            .context("Unknown opening diagnostic page")?;
        Ok(Self {
            scenario,
            page,
            phase: 0,
            choose_menu_open: false,
            samples: Vec::new(),
            callbacks: Vec::new(),
            recording: None,
        })
    }

    pub(super) fn reduce_motion(&self) -> bool {
        self.scenario.reduced_motion
    }

    pub(super) fn set_timer(window: HWND, milliseconds: u32) {
        if unsafe { SetTimer(window, DIAG_TIMER, milliseconds, None) } == 0 {
            unsafe { PostQuitMessage(1) };
        }
    }

    pub(super) fn begin(&mut self, opening: Opening) {
        if matches!(
            (&self.scenario.record, opening),
            (Some(RecordedOpening::Launch), Opening::Launch)
                | (Some(RecordedOpening::Tray), Opening::Tray)
        ) {
            self.recording = Some(Recording::default());
        }
    }

    pub(super) fn on_tray_callback(&mut self, payload: LPARAM) {
        self.callbacks.push(json!({
            "code": payload as u32 & 0xffff,
            "menu_open": self.choose_menu_open,
        }));
    }

    pub(super) fn take_menu_selection(&mut self) -> bool {
        std::mem::take(&mut self.choose_menu_open)
    }

    fn post_open(&mut self, app: &App, menu: bool) {
        self.choose_menu_open = menu;
        let code = match (app.tray.version_4, menu) {
            (true, true) => WM_CONTEXTMENU,
            (true, false) => NIN_SELECT,
            (false, true) => WM_RBUTTONUP,
            (false, false) => WM_LBUTTONUP,
        };
        let payload = if app.tray.version_4 {
            code | (1 << 16)
        } else {
            code
        };
        post(
            app.window,
            TRAY,
            usize::from(!app.tray.version_4),
            payload as LPARAM,
        );
    }

    pub(super) fn step(mut self, app: &mut App) -> Option<Self> {
        let report = app.report.as_mut().unwrap();
        let state = [
            "startup",
            "startup settled",
            "hidden",
            "hidden settled",
            "opened",
            "open settled",
            "Open while visible",
        ][self.phase];
        self.samples.push(json!({
            "state": state,
            "page": format!("{:?}", app.page),
            "ms": report.start.elapsed().as_millis(), "cpu_ms": cpu_milliseconds(),
            "render": app.renders, "present": app.presents, "intro": app.intro.is_some(),
            "full_visible": unsafe { IsWindowVisible(app.window) } != 0,
            "compact_visible": unsafe { IsWindowVisible(app.compact_window) } != 0,
            "interactive": app.visible && app.intro.is_none() && !app.hits.is_empty(),
        }));
        let settle = if self.scenario.settle { 5500 } else { 150 };
        let delay = match self.phase {
            0 => settle,
            1 => {
                app.set_page(self.page);
                if app.visible {
                    post(app.active_popup, WM_CLOSE, 0, 0);
                }
                250
            }
            2 => settle,
            3 => {
                self.post_open(app, self.scenario.menu);
                220
            }
            4 => {
                if app.intro.is_some()
                    && let Some(skip) = self.scenario.skip
                {
                    let (input, message, key, position) = match skip {
                        Skip::Escape => ("keyboard", WM_KEYDOWN, VK_ESCAPE as WPARAM, 0),
                        Skip::Click => ("pointer", WM_LBUTTONDOWN, 0, (24 << 16) | 24),
                    };
                    report.intro_skip = Some((Instant::now(), input));
                    post(app.active_popup, message, key, position);
                }
                1900
            }
            5 => {
                self.post_open(app, true);
                250
            }
            _ => {
                let result = self.save(app);
                if let Err(error) = &result {
                    eprintln!("{error:#}");
                }
                unsafe { PostQuitMessage(i32::from(result.is_err())) };
                return None;
            }
        };
        self.phase += 1;
        Self::set_timer(app.window, delay);
        Some(self)
    }

    fn save(self, app: &App) -> Result<()> {
        let report = app.report.as_ref().unwrap();
        let video = self
            .recording
            .map(|capture| capture.save(&report.path))
            .transpose()?;
        let result = json!({
            "pid": std::process::id(), "backend": "GDI+ into a memory DIB; BitBlt or UpdateLayeredWindow",
            "native_tray_registered": app.tray.registered, "tray_version_4": app.tray.version_4,
            "tray_icon_rect": app.tray.rect().is_some(), "initial_splash": report.initial_splash,
            "system_animations": client_animations_enabled(),
            "launch_preference": app.prefs.show_splash_on_launch,
            "tray_preference": app.prefs.show_splash_from_tray,
            "samples": self.samples, "callbacks": self.callbacks,
            "intros": report.intros, "opening_frames": report.opening_frames, "video": video,
        });
        std::fs::write(&report.path, serde_json::to_vec_pretty(&result)?)?;
        Ok(())
    }
}

fn post(window: HWND, message: u32, w: WPARAM, l: LPARAM) {
    // Both the target window and the diagnostic message pump belong to this process.
    if unsafe { PostMessageW(window, message, w, l) } == 0 {
        unsafe { PostQuitMessage(1) };
    }
}

#[derive(Default)]
struct Recording {
    start: Option<Instant>,
    size: (i32, i32),
    frames: Vec<(f64, bool)>,
    pixels: Vec<Vec<u8>>,
}

impl Recording {
    fn save(self, report_path: &Path) -> Result<Value> {
        ensure!(
            self.frames.len() > 2 && self.frames.last().is_some_and(|(_, splash)| !splash),
            "Recording never reached the interactive window"
        );
        let mut file = BufWriter::new(std::fs::File::create(report_path.with_extension("bgrx"))?);
        for pixels in self.pixels {
            file.write_all(&pixels)?;
        }
        file.flush()?;
        Ok(json!({
            "width": self.size.0, "height": self.size.1, "frames": self.frames,
        }))
    }
}

impl App {
    pub(super) fn record_opening_probe_frame(&mut self) {
        let Some(report) = &mut self.report else {
            return;
        };
        let Some(recording) = report
            .opening_probe
            .as_mut()
            .and_then(|probe| probe.recording.as_mut())
        else {
            return;
        };
        let splash = self.intro.is_some();
        if recording.frames.last().is_some_and(|(_, splash)| !splash) {
            return;
        }
        if recording.start.is_none()
            && (report.intro_start.is_none()
                || report
                    .opening_frames
                    .last()
                    .is_none_or(|frame| frame["presented"] != true))
        {
            return;
        }
        if unsafe { IsWindowVisible(self.active_popup) } == 0 {
            return;
        }
        let Some(surface) = self.surface.as_ref() else {
            return;
        };
        let now = Instant::now();
        let size = (surface.width, surface.height);
        let pixels = surface.dib_pixels();
        if recording.start.is_none() {
            recording.size = size;
        }
        if size != recording.size
            || recording.frames.len() == MAX_RECORDING_FRAMES
            || (recording.frames.len() + 1) * pixels.len() > MAX_RECORDING_BYTES
        {
            unsafe { PostQuitMessage(1) };
            return;
        }
        let first = *recording.start.get_or_insert(now);
        recording
            .frames
            .push((now.duration_since(first).as_secs_f64(), splash));
        recording.pixels.push(pixels.to_vec());
    }
}
