use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect},
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::{SPI_GETWORKAREA, SystemParametersInfoW},
    },
};

const DEFAULT_ZOOM: u16 = 100;
const MIN_ZOOM: u16 = 80;
const MAX_ZOOM: u16 = 160;
const DPI_BASE: f32 = 96.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowPlacement {
    pub x: i32,
    pub y: i32,
    #[serde(default = "default_zoom")]
    pub zoom_percent: u16,
}

fn default_zoom() -> u16 {
    DEFAULT_ZOOM
}

impl WindowPlacement {
    pub fn from_bounds(rect: RECT, zoom_percent: u16) -> Self {
        Self {
            x: rect.left,
            y: rect.top,
            zoom_percent,
        }
    }

    pub fn origin(self) -> POINT {
        POINT {
            x: self.x,
            y: self.y,
        }
    }

    fn monitor_probe(self, (width, height): (i32, i32)) -> RECT {
        RECT {
            left: self.x,
            top: self.y,
            right: self.x.saturating_add(width),
            bottom: self.y.saturating_add(height),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Layout {
    work: RECT,
    dpi: u32,
    tray: Option<RECT>,
    saved: Option<WindowPlacement>,
}

impl Layout {
    pub fn for_opening(
        saved: Option<WindowPlacement>,
        tray: Option<RECT>,
        cursor: POINT,
        logical: (i32, i32),
    ) -> Option<Self> {
        let probe = saved
            .map(|record| record.monitor_probe(logical))
            .or(tray)
            .unwrap_or(RECT {
                left: cursor.x,
                top: cursor.y,
                right: cursor.x.saturating_add(1),
                bottom: cursor.y.saturating_add(1),
            });
        // SAFETY: all probes and output structures are initialized for their Win32 API calls.
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = unsafe { MonitorFromRect(&probe, MONITOR_DEFAULTTONEAREST) };
        let mut dpi = 96;
        let mut dpi_y = 96;
        let work = if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
            if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) } < 0 {
                dpi = 96;
            }
            info.rcWork
        } else {
            let mut work = RECT::default();
            if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut work).cast(), 0) } == 0
            {
                return None;
            }
            work
        };
        (work.right > work.left && work.bottom > work.top).then_some(Self {
            work,
            dpi,
            tray,
            saved,
        })
    }

    pub fn zoom(self) -> u16 {
        self.saved.map_or(DEFAULT_ZOOM, |saved| {
            saved.zoom_percent.clamp(MIN_ZOOM, MAX_ZOOM)
        })
    }

    pub fn scale(self, (width, height): (i32, i32)) -> f32 {
        let (available_width, available_height) = self.size();
        let usable = |length: i32| (length - 20).max(1).min(4096) as f32;
        (self.dpi.max(1) as f32 / DPI_BASE * f32::from(self.zoom()) / 100.)
            .min(usable(available_width) / width as f32)
            .min(usable(available_height) / height as f32)
    }

    pub fn size(self) -> (i32, i32) {
        (
            self.work.right - self.work.left,
            self.work.bottom - self.work.top,
        )
    }

    pub fn with_saved(self, saved: WindowPlacement) -> Self {
        Self {
            saved: Some(saved),
            ..self
        }
    }

    pub fn zoom_for_scale(self, scale: f32) -> u16 {
        (100. * scale * DPI_BASE / self.dpi.max(1) as f32)
            .round()
            .clamp(f32::from(MIN_ZOOM), f32::from(MAX_ZOOM)) as u16
    }

    pub fn fitted_origin(self, (width, height): (i32, i32)) -> POINT {
        let right = (self.work.right - width).max(self.work.left);
        let bottom = (self.work.bottom - height).max(self.work.top);
        let desired = self
            .saved
            .map_or_else(|| self.tray_origin(width, height), WindowPlacement::origin);
        POINT {
            x: desired.x.clamp(self.work.left, right),
            y: desired.y.clamp(self.work.top, bottom),
        }
    }

    fn tray_origin(self, width: i32, height: i32) -> POINT {
        let work = self.work;
        const MARGIN: i32 = 10;
        let mut point = POINT {
            x: work.right - width - MARGIN,
            y: work.bottom - height - MARGIN,
        };
        if let Some(tray) = self.tray {
            if tray.bottom <= work.top {
                point.x = tray.right - width;
                point.y = work.top + MARGIN;
            } else if tray.right <= work.left {
                point.x = work.left + MARGIN;
                point.y = tray.bottom - height;
            } else if tray.left >= work.right {
                point.y = tray.bottom - height;
            } else {
                point.x = tray.right - width;
            }
        }
        point
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secondary(dpi: u32) -> Layout {
        Layout {
            work: RECT {
                left: -1600,
                top: -150,
                right: 0,
                bottom: 710,
            },
            dpi,
            saved: None,
            tray: None,
        }
    }

    #[test]
    fn restores_negative_coordinates_and_respects_the_work_area() {
        let layout = secondary(144);
        let size = (720, 570);
        let fit = |x, y| {
            layout
                .with_saved(WindowPlacement {
                    x,
                    y,
                    zoom_percent: 100,
                })
                .fitted_origin(size)
        };
        let valid = fit(-1300, -115);
        assert_eq!((valid.x, valid.y), (-1300, -115));
        let detached = fit(i32::MAX, i32::MIN);
        assert_eq!((detached.x, detached.y), (-720, -150));
        assert_eq!(fit(-1600, 800).y + size.1, layout.work.bottom);
    }

    #[test]
    fn logical_size_follows_dpi_until_the_window_would_not_fit() {
        let saved = WindowPlacement {
            x: -1100,
            y: 0,
            zoom_percent: 125,
        };
        let width = 310;
        let height = 570;
        assert_eq!(secondary(96).with_saved(saved).scale((width, height)), 1.25);
        let scaled = secondary(144).with_saved(saved).scale((width, height));
        assert_eq!((scaled * height as f32).round(), 840.);
        assert_eq!(secondary(144).zoom_for_scale(1.5), 100);
    }

    #[test]
    fn first_open_places_the_panel_beside_the_tray() {
        let mut layout = secondary(96);
        layout.tray = Some(RECT {
            left: -115,
            top: 715,
            right: -90,
            bottom: 735,
        });
        let (width, height) = (310, 570);
        let origin = layout.fitted_origin((width, height));
        assert_eq!(origin.x + width, -90);
        assert_eq!(origin.y + height, 700);
    }
}
