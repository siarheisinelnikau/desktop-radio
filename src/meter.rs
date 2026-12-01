use crate::audio::{METER_SIZE, Signal};
use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use std::{sync::Arc, time::Instant};

pub(crate) struct Meter {
    fft: Arc<dyn Fft<f32>>,
    window: [f32; METER_SIZE],
    input: [Complex32; METER_SIZE],
    spectrum: [f32; 16],
    waveform: [f32; 100],
    spectrum_target: [f32; 16],
    waveform_target: [f32; 100],
    ready: bool,
    revision: u64,
    updated: Instant,
}

impl Meter {
    pub(crate) fn new() -> Self {
        Self {
            fft: FftPlanner::new().plan_fft_forward(METER_SIZE),
            window: std::array::from_fn(|i| {
                0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / (METER_SIZE - 1) as f32).cos()
            }),
            input: [Complex32::new(0., 0.); METER_SIZE],
            spectrum: [0.; 16],
            waveform: [0.; 100],
            spectrum_target: [0.; 16],
            waveform_target: [0.; 100],
            ready: false,
            revision: 0,
            updated: Instant::now(),
        }
    }

    pub(crate) fn reset(&mut self) {
        self.ready = false;
        self.spectrum.fill(0.);
        self.waveform.fill(0.);
        self.spectrum_target.fill(0.);
        self.waveform_target.fill(0.);
    }
    pub(crate) fn spectrum(&self) -> &[f32] {
        if self.ready { &self.spectrum } else { &[] }
    }
    pub(crate) fn waveform(&self) -> &[f32] {
        if self.ready { &self.waveform } else { &[] }
    }

    pub(crate) fn update(&mut self, signal: Signal, smooth: bool, waveform: bool) -> bool {
        let fresh = signal.revision != 0 && signal.revision != self.revision;
        if fresh {
            self.revision = signal.revision;
            if waveform {
                let count = self.waveform_target.len();
                for (index, target) in self.waveform_target.iter_mut().enumerate() {
                    let low = index * METER_SIZE / count;
                    let high = (index + 1) * METER_SIZE / count;
                    *target =
                        signal.values[low..high].iter().sum::<f32>() / (high - low) as f32 * 2.2;
                }
            } else {
                self.analyze_spectrum(&signal);
            }
        }
        if !self.ready && !fresh {
            return false;
        }
        let now = Instant::now();
        let seconds = now.duration_since(self.updated).as_secs_f32();
        self.updated = now;
        let animate = self.ready && smooth;
        let first = !self.ready;
        self.ready = true;
        let changed = if waveform {
            follow_signal(
                &mut self.waveform,
                &self.waveform_target,
                animate,
                seconds,
                58.,
                58.,
            )
        } else {
            follow_signal(
                &mut self.spectrum,
                &self.spectrum_target,
                animate,
                seconds,
                58.,
                8.,
            )
        };
        first || changed
    }

    fn analyze_spectrum(&mut self, signal: &Signal) {
        for (index, buffered) in self.input.iter_mut().enumerate() {
            *buffered = Complex32::new(signal.values[index] * self.window[index], 0.);
        }
        self.fft.process(&mut self.input);
        for (index, target) in self.spectrum_target.iter_mut().enumerate() {
            let bin = |step: usize| {
                (39. * 1.45_f32.powi(step as i32) * METER_SIZE as f32 / signal.rate as f32) as usize
            };
            let start = bin(index).clamp(1, METER_SIZE / 2 - 1);
            let end = bin(index + 1).clamp(start + 1, METER_SIZE / 2);
            let power = self.input[start..end]
                .iter()
                .map(|bin| bin.norm_sqr())
                .fold(0., f32::max);
            let db = 10.
                * (power * 16. / (METER_SIZE * METER_SIZE) as f32)
                    .max(1e-10)
                    .log10();
            *target = ((db + 61.) / 61.).clamp(0., 1.);
        }
    }
}

fn follow_signal(
    levels: &mut [f32],
    targets: &[f32],
    animate: bool,
    seconds: f32,
    attack: f32,
    release: f32,
) -> bool {
    let rising = 1. - (-seconds * attack).exp();
    let falling = 1. - (-seconds * release).exp();
    let mut changed = false;
    for (level, &target) in levels.iter_mut().zip(targets) {
        let delta = target - *level;
        let next = if !animate || delta.abs() < 0.005 {
            target
        } else {
            *level + delta * if delta > 0. { rising } else { falling }
        };
        changed |= next != *level;
        *level = next;
    }
    changed
}
