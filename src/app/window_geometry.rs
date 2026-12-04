use super::*;
use crate::placement::{WindowAnchor, WindowPlacement};

#[derive(Clone, Copy)]
enum Gesture {
    Move,
    Resize,
}

pub(super) struct WindowDrag {
    gesture: Gesture,
    pointer: POINT,
    window: RECT,
    candidate: Option<WindowPlacement>,
}

impl App {
    fn compact_destination(&self) -> bool {
        self.page == Page::Player && self.prefs.station_list_collapsed
    }

    fn surface_size(compact: bool) -> (i32, i32) {
        (if compact { COMPACT_WIDTH } else { WIDTH }, HEIGHT)
    }

    fn saved_placement(&self, compact: bool) -> Option<WindowPlacement> {
        if compact {
            self.prefs.compact_window
        } else {
            self.prefs.main_window
        }
    }

    pub(super) fn restore_popup_layout(&mut self) {
        let compact = self.compact_destination();
        if self.prefs.window_anchor.is_none() {
            self.prefs.window_anchor = self.legacy_anchor();
        }
        if let Some(layout) =
            self.layout_for(self.saved_placement(compact), self.prefs.window_anchor)
        {
            self.use_layout(layout, compact);
        }
    }

    fn legacy_anchor(&self) -> Option<WindowAnchor> {
        // Keep the opening view at its old position when upgrading from separate placements.
        let preferred = self.prefs.station_list_collapsed;
        let (compact, saved) = self
            .saved_placement(preferred)
            .map(|saved| (preferred, saved))
            .or_else(|| {
                self.saved_placement(!preferred)
                    .map(|saved| (!preferred, saved))
            })?;
        let layout = self.layout_for(Some(saved), None)?;
        let (width, height) = Self::surface_size(compact);
        let scale = layout.scale((width, height));
        let pixels = |length| (length as f32 * scale).round().max(1.) as i32;
        let size = (pixels(width), pixels(height));
        Some(WindowAnchor::from_origin(
            layout.fitted_origin(size),
            size.0,
        ))
    }

    pub(super) fn can_animate_panel_resize(&self, compact: bool) -> bool {
        let Some(layout) = self.popup_layout else {
            return false;
        };
        let target = self
            .saved_placement(compact)
            .map_or(layout, |saved| layout.with_saved(saved));
        // A width-only transition would overshoot when the destination uses a different scale.
        (self.scale - target.scale(Self::surface_size(compact))).abs() <= 0.0001
    }

    fn layout_for(
        &self,
        saved: Option<WindowPlacement>,
        anchor: Option<WindowAnchor>,
    ) -> Option<Layout> {
        let mut cursor = POINT::default();
        unsafe { GetCursorPos(&mut cursor) };
        Layout::for_opening(saved, anchor, self.tray.rect(), cursor)
    }

    fn use_layout(&mut self, layout: Layout, compact: bool) {
        let scale = layout.scale(Self::surface_size(compact));
        if (self.scale - scale).abs() > 0.0001 {
            self.scale = scale;
            self.update_edit();
            self.surface = None;
            self.dirty = true;
        }
        let (width, height) = layout.size();
        self.popup_limit = (
            self.pixel(WIDTH as f32).clamp(1, width.min(4096)),
            self.pixel(HEIGHT as f32).clamp(1, height.min(4096)),
        );
        self.popup_layout = Some(layout);
    }

    pub(super) fn popup_origin(&self, size: (i32, i32)) -> POINT {
        if let Some(WindowDrag {
            gesture: Gesture::Move,
            candidate: Some(record),
            ..
        }) = &self.window_drag
        {
            return record.origin();
        }
        self.popup_layout
            .map_or_else(POINT::default, |layout| layout.fitted_origin(size))
    }

    pub(super) fn reflow_popup(&mut self) {
        if self.visible && self.window_drag.is_none() {
            self.reset_panel_resize();
            self.restore_popup_layout();
            if self.intro.is_some() && self.active_popup == self.window {
                self.position_popup(self.popup_limit);
                self.mark_dirty();
            } else {
                self.present_panel_resize();
            }
        }
    }

    fn gesture_at(&self, x: f32, y: f32) -> Option<Gesture> {
        if !self.visible
            || self.intro.is_some()
            || self.panel_resize.is_some()
            || self.at(x, y).is_some()
        {
            return None;
        }
        let width = self.popup_extent.0 as f32 / self.scale;
        let height = self.popup_extent.1 as f32 / self.scale;
        if !(0. ..width).contains(&x) || !(0. ..height).contains(&y) {
            return None;
        }
        if y < ui::HEADER_HEIGHT {
            Some(Gesture::Move)
        } else if x >= width - ui::RESIZE_GRIP && y >= height - ui::RESIZE_GRIP {
            Some(Gesture::Resize)
        } else {
            None
        }
    }

    pub(super) fn set_geometry_cursor(&self, hwnd: HWND) -> bool {
        let mut point = POINT::default();
        if unsafe { GetCursorPos(&mut point) == 0 || ScreenToClient(hwnd, &mut point) == 0 } {
            return false;
        }
        let gesture = self
            .window_drag
            .as_ref()
            .map(|drag| drag.gesture)
            .or_else(|| self.gesture_at(point.x as f32 / self.scale, point.y as f32 / self.scale));
        let Some(gesture) = gesture else { return false };
        let icon = match gesture {
            Gesture::Move => IDC_SIZEALL,
            Gesture::Resize => IDC_SIZENWSE,
        };
        unsafe { SetCursor(LoadCursorW(null_mut(), icon)) };
        true
    }

    pub(super) fn begin_window_drag(&mut self, hwnd: HWND, x: f32, y: f32) {
        let Some(gesture) = self.gesture_at(x, y) else {
            return;
        };
        let mut window = RECT::default();
        let mut pointer = POINT {
            x: self.pixel(x),
            y: self.pixel(y),
        };
        if unsafe {
            IsIconic(hwnd) != 0
                || GetWindowRect(hwnd, &mut window) == 0
                || ClientToScreen(hwnd, &mut pointer) == 0
        } {
            return;
        }
        self.window_drag = Some(WindowDrag {
            gesture,
            pointer,
            window,
            candidate: None,
        });
        if self.report.is_none() {
            unsafe { SetCapture(hwnd) };
        }
    }

    pub(super) fn move_window_drag(&mut self, hwnd: HWND, x: f32, y: f32) {
        let mut point = POINT {
            x: self.pixel(x),
            y: self.pixel(y),
        };
        if unsafe { ClientToScreen(hwnd, &mut point) } == 0 {
            return;
        }
        let Some(layout) = self.popup_layout else {
            return;
        };
        let compact = self.compact_destination();
        let drag = self.window_drag.as_mut().unwrap();
        let (dx, dy) = (point.x - drag.pointer.x, point.y - drag.pointer.y);
        if dx == 0 && dy == 0 && drag.candidate.is_none() {
            return;
        }
        let mut record = drag
            .candidate
            .unwrap_or_else(|| WindowPlacement::from_bounds(drag.window, layout.zoom()));
        match drag.gesture {
            Gesture::Move => {
                record.x = drag.window.left.saturating_add(dx);
                record.y = drag.window.top.saturating_add(dy);
                drag.candidate = Some(record);
                unsafe {
                    SetWindowPos(
                        hwnd,
                        null_mut(),
                        record.x,
                        record.y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
            }
            Gesture::Resize => {
                let (width, height) = Self::surface_size(compact);
                let x_scale = dx as f32 / width as f32;
                let y_scale = dy as f32 / height as f32;
                let delta = if x_scale.abs() >= y_scale.abs() {
                    x_scale
                } else {
                    y_scale
                };
                let starting_scale = (drag.window.bottom - drag.window.top) as f32 / height as f32;
                record.zoom_percent = layout.zoom_for_scale(starting_scale + delta);
                if layout.zoom() == record.zoom_percent {
                    return;
                }
                drag.candidate = Some(record);
                self.use_layout(layout.with_saved(record), compact);
                if !compact {
                    self.position_popup(self.popup_limit);
                }
                self.mark_dirty();
            }
        }
    }

    pub(super) fn finish_window_drag(&mut self, commit: bool, release: bool) {
        let Some(drag) = self.window_drag.take() else {
            return;
        };
        if release && self.report.is_none() {
            unsafe { ReleaseCapture() };
        }
        let Some(record) = drag.candidate else { return };
        if commit && let Some(layout) = self.layout_for(Some(record), None) {
            let compact = self.compact_destination();
            self.use_layout(layout, compact);
            let width = self.pixel(Self::surface_size(compact).0 as f32).max(1);
            let origin = self.popup_origin((width, self.popup_limit.1));
            self.prefs.remember_player_placement(
                compact,
                WindowPlacement {
                    x: origin.x,
                    y: origin.y,
                    ..record
                },
                WindowAnchor::from_origin(origin, width),
            );
            self.restore_popup_layout();
            self.save_later();
        } else {
            self.restore_popup_layout();
        }
        if self.visible {
            self.present_panel_resize();
        }
    }
}
