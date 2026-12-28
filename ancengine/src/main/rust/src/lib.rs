//! Allocation-free narrowband ANC DSP core.
//! Android audio I/O remains in Oboe/C++; this crate owns the per-sample DSP.

use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU32, Ordering};

const TABLE_SIZE: usize = 2048;
const PATH_TAPS: usize = 512;
const DEFAULT_DELAY: usize = 200;
const MAX_OUTPUT: f32 = 0.25;
const EPSILON: f32 = 1.0e-6;

pub struct Dsp {
    sample_rate_bits: AtomicU32,
    sine: [f32; TABLE_SIZE],
    cosine: [f32; TABLE_SIZE],
    phase: f64,
    frequency_bits: AtomicU32,
    gain_bits: AtomicU32,
    phase_offset_bits: AtomicU32,
    weights: [f32; 2],
    history_cos: [f32; PATH_TAPS],
    history_sin: [f32; PATH_TAPS],
    history_head: usize,
    path_gain: f32,
    step_size: f32,
}

impl Dsp {
    fn new(sample_rate: f32) -> Self {
        let sr = if sample_rate.is_finite() && sample_rate >= 8_000.0 { sample_rate } else { 48_000.0 };
        let mut sine = [0.0; TABLE_SIZE];
        let mut cosine = [0.0; TABLE_SIZE];
        for i in 0..TABLE_SIZE {
            let angle = TAU * i as f32 / TABLE_SIZE as f32;
            sine[i] = angle.sin();
            cosine[i] = angle.cos();
        }
        Self {
            sample_rate_bits: AtomicU32::new(sr.to_bits()), sine, cosine, phase: 0.0,
            frequency_bits: AtomicU32::new(0.0f32.to_bits()),
            gain_bits: AtomicU32::new(0.5f32.to_bits()),
            phase_offset_bits: AtomicU32::new(0.0f32.to_bits()),
            weights: [0.0; 2], history_cos: [0.0; PATH_TAPS],
            history_sin: [0.0; PATH_TAPS], history_head: 0,
            path_gain: 1.0, step_size: 0.005,
        }
    }

    #[inline]
    fn table_sample(&self, phase: f64) -> (f32, f32) {
        let wrapped = phase.rem_euclid(TABLE_SIZE as f64);
        let index = wrapped as usize;
        let next = (index + 1) & (TABLE_SIZE - 1);
        let frac = (wrapped - index as f64) as f32;
        let cos = self.cosine[index] + (self.cosine[next] - self.cosine[index]) * frac;
        let sin = self.sine[index] + (self.sine[next] - self.sine[index]) * frac;
        (cos, sin)
    }

    #[inline]
    fn secondary(&mut self, cos_ref: f32, sin_ref: f32) -> (f32, f32) {
        self.history_cos[self.history_head] = cos_ref;
        self.history_sin[self.history_head] = sin_ref;
        let delayed = (self.history_head + PATH_TAPS - DEFAULT_DELAY) % PATH_TAPS;
        let out = (self.history_cos[delayed] * self.path_gain, self.history_sin[delayed] * self.path_gain);
        self.history_head = (self.history_head + 1) % PATH_TAPS;
        out
    }

    fn process(&mut self, input: &[f32], output: &mut [f32]) {
        let frames = input.len().min(output.len());
        let hz = f32::from_bits(self.frequency_bits.load(Ordering::Relaxed));
        let gain = f32::from_bits(self.gain_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0);
        let offset = f32::from_bits(self.phase_offset_bits.load(Ordering::Relaxed));
        let valid_hz = if hz.is_finite() { hz.clamp(0.0, self.sample_rate * 0.45) } else { 0.0 };
        let phase_offset = if offset.is_finite() { offset.clamp(-TAU, TAU) } else { 0.0 };
        let sample_rate = f32::from_bits(self.sample_rate_bits.load(Ordering::Relaxed)).max(8_000.0);
        let increment = valid_hz as f64 * TABLE_SIZE as f64 / sample_rate as f64;
        let offset_steps = phase_offset as f64 * TABLE_SIZE as f64 / TAU as f64;

        for i in 0..frames {
            let (base_cos, base_sin) = self.table_sample(self.phase + offset_steps);
            let cos_ref = base_cos * gain;
            let sin_ref = base_sin * gain;
            let y = (self.weights[0] * cos_ref + self.weights[1] * sin_ref).clamp(-MAX_OUTPUT, MAX_OUTPUT);
            output[i] = if y.is_finite() { y } else { 0.0 };

            let (filtered_cos, filtered_sin) = self.secondary(cos_ref, sin_ref);
            let error = if input[i].is_finite() { input[i] } else { 0.0 };
            let power = filtered_cos * filtered_cos + filtered_sin * filtered_sin + EPSILON;
            let mu = self.step_size / power;
            self.weights[0] = (0.99999 * self.weights[0] - mu * error * filtered_cos).clamp(-2.0, 2.0);
            self.weights[1] = (0.99999 * self.weights[1] - mu * error * filtered_sin).clamp(-2.0, 2.0);
            self.phase = (self.phase + increment).rem_euclid(TABLE_SIZE as f64);
        }
        output[frames..].fill(0.0);
    }

    fn reset(&mut self) {
        self.weights = [0.0; 2];
        self.history_cos.fill(0.0);
        self.history_sin.fill(0.0);
        self.history_head = 0;
        self.phase = 0.0;
    }
}

#[no_mangle]
pub extern "C" fn ah_dsp_create(sample_rate: f32) -> *mut Dsp { Box::into_raw(Box::new(Dsp::new(sample_rate))) }

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_destroy(engine: *mut Dsp) {
    if !engine.is_null() {
        // SAFETY: caller passes a pointer returned by ah_dsp_create exactly once.
        drop(unsafe { Box::from_raw(engine) });
    }
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_set_sample_rate(engine: *mut Dsp, sample_rate: f32) {
    if let Some(engine) = unsafe { engine.as_ref() } {
        if sample_rate.is_finite() && (8_000.0..=192_000.0).contains(&sample_rate) {
            engine.sample_rate_bits.store(sample_rate.to_bits(), Ordering::Relaxed);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_set_frequency(engine: *mut Dsp, hz: f32) {
    if let Some(engine) = unsafe { engine.as_ref() } {
        engine.frequency_bits.store(hz.to_bits(), Ordering::Relaxed);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_set_parameters(engine: *mut Dsp, gain_percent: f32, phase_degrees: f32) {
    if let Some(engine) = unsafe { engine.as_ref() } {
        let gain = if gain_percent.is_finite() { gain_percent.clamp(0.0, 100.0) / 100.0 } else { 0.0 };
        let phase = if phase_degrees.is_finite() { phase_degrees.clamp(-360.0, 360.0) * TAU / 360.0 } else { 0.0 };
        engine.gain_bits.store(gain.to_bits(), Ordering::Relaxed);
        engine.phase_offset_bits.store(phase.to_bits(), Ordering::Relaxed);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_process(engine: *mut Dsp, input: *const f32, output: *mut f32, frames: usize) {
    if engine.is_null() || output.is_null() { return; }
    // SAFETY: Oboe supplies valid buffers for exactly frames samples for this callback.
    let dsp = unsafe { &mut *engine };
    let out = unsafe { std::slice::from_raw_parts_mut(output, frames) };
    if input.is_null() { out.fill(0.0); return; }
    let inp = unsafe { std::slice::from_raw_parts(input, frames) };
    dsp.process(inp, out);
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_reset(engine: *mut Dsp) {
    if let Some(engine) = unsafe { engine.as_mut() } { engine.reset(); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_finite_and_limited() {
        let mut dsp = Dsp::new(48_000.0);
        dsp.frequency_bits.store(120.0f32.to_bits(), Ordering::Relaxed);
        let input = vec![0.8; 4096];
        let mut output = vec![0.0; 4096];
        dsp.process(&input, &mut output);
        assert!(output.iter().all(|v| v.is_finite() && v.abs() <= MAX_OUTPUT));
    }

    #[test]
    fn invalid_frequency_and_parameters_do_not_hang() {
        let mut dsp = Dsp::new(48_000.0);
        dsp.frequency_bits.store(f32::INFINITY.to_bits(), Ordering::Relaxed);
        dsp.phase_offset_bits.store(f32::NAN.to_bits(), Ordering::Relaxed);
        let mut output = [0.0; 64];
        dsp.process(&[0.0; 64], &mut output);
        assert!(output.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn output_tail_is_silenced_when_buffers_differ() {
        let mut dsp = Dsp::new(48_000.0);
        let mut output = [9.0; 8];
        dsp.process(&[0.0; 3], &mut output);
        assert_eq!(&output[3..], &[0.0; 5]);
    }

    #[test]
    fn reset_clears_adaptive_state_and_delay_line() {
        let mut dsp = Dsp::new(48_000.0);
        dsp.weights = [1.0, -1.0];
        dsp.history_cos.fill(0.5);
        dsp.reset();
        assert_eq!(dsp.weights, [0.0; 2]);
        assert!(dsp.history_cos.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn frequency_is_bounded_before_phase_advance() {
        let mut dsp = Dsp::new(48_000.0);
        dsp.frequency_bits.store(1.0e30f32.to_bits(), Ordering::Relaxed);
        let mut output = [0.0; 1000];
        dsp.process(&[0.0; 1000], &mut output);
        assert!(dsp.phase.is_finite());
        assert!(dsp.phase >= 0.0 && dsp.phase < TABLE_SIZE as f64);
    }
}
