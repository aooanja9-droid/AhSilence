//! Allocation-free narrowband ANC DSP core.
//! Oboe owns device I/O; this crate owns the per-sample DSP.

use std::cell::UnsafeCell;
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicU32, Ordering};

const TABLE_SIZE: usize = 2048;
const PATH_TAPS: usize = 512;
const DEFAULT_DELAY: usize = 200;
const MAX_OUTPUT: f32 = 0.25;
const EPSILON: f32 = 1.0e-6;

struct Parameters {
    sample_rate_bits: AtomicU32,
    frequency_bits: AtomicU32,
    gain_bits: AtomicU32,
    phase_offset_bits: AtomicU32,
    path_delay_bits: AtomicU32,
}

struct State {
    sample_rate: f32,
    sine: [f32; TABLE_SIZE],
    cosine: [f32; TABLE_SIZE],
    phase: f64,
    current_gain: f32,
    current_phase_offset: f32,
    weights: [f32; 2],
    history_cos: [f32; PATH_TAPS],
    history_sin: [f32; PATH_TAPS],
    history_head: usize,
    step_size: f32,
}

pub struct Dsp {
    params: Parameters,
    // Only the single Oboe callback thread may access State; reset is called after stream stop.
    state: UnsafeCell<State>,
}

// Parameters are atomic. State is single-writer and only accessed by the audio callback,
// or by reset after Oboe has stopped and joined that callback.
unsafe impl Sync for Dsp {}

impl Dsp {
    fn new(sample_rate: f32) -> Self {
        let sr = if sample_rate.is_finite() && (8_000.0..=192_000.0).contains(&sample_rate) {
            sample_rate
        } else { 48_000.0 };
        let mut sine = [0.0; TABLE_SIZE];
        let mut cosine = [0.0; TABLE_SIZE];
        for i in 0..TABLE_SIZE {
            let angle = TAU * i as f32 / TABLE_SIZE as f32;
            sine[i] = angle.sin();
            cosine[i] = angle.cos();
        }
        Self {
            params: Parameters {
                sample_rate_bits: AtomicU32::new(sr.to_bits()),
                frequency_bits: AtomicU32::new(0.0f32.to_bits()),
                gain_bits: AtomicU32::new(0.5f32.to_bits()),
                phase_offset_bits: AtomicU32::new(0.0f32.to_bits()),
                path_delay_bits: AtomicU32::new(DEFAULT_DELAY as u32),
            },
            state: UnsafeCell::new(State {
                sample_rate: sr, sine, cosine, phase: 0.0, current_gain: 0.5,
                current_phase_offset: 0.0, weights: [0.0; 2],
                history_cos: [0.0; PATH_TAPS], history_sin: [0.0; PATH_TAPS],
                history_head: 0, step_size: 0.005,
            }),
        }
    }

    #[inline]
    fn process(&self, input: &[f32], output: &mut [f32]) {
        // SAFETY: the engine contract guarantees one serialized Oboe callback;
        // reset is only called after stopping that stream.
        let state = unsafe { &mut *self.state.get() };
        let frames = input.len().min(output.len());
        let hz = f32::from_bits(self.params.frequency_bits.load(Ordering::Relaxed));
        let target_gain = f32::from_bits(self.params.gain_bits.load(Ordering::Relaxed)).clamp(0.0, 1.0);
        let target_offset = f32::from_bits(self.params.phase_offset_bits.load(Ordering::Relaxed));
        let safe_target_offset = if target_offset.is_finite() { target_offset.clamp(-TAU, TAU) } else { 0.0 };
        let path_delay = (self.params.path_delay_bits.load(Ordering::Relaxed) as usize).min(PATH_TAPS - 1);
        let sr = f32::from_bits(self.params.sample_rate_bits.load(Ordering::Relaxed));
        if sr.is_finite() && (8_000.0..=192_000.0).contains(&sr) { state.sample_rate = sr; }

        if frames == 0 { output.fill(0.0); return; }
        let valid_hz = if hz.is_finite() { hz.clamp(0.0, state.sample_rate * 0.45) } else { 0.0 };
        let increment = valid_hz as f64 * TABLE_SIZE as f64 / state.sample_rate as f64;
        let gain_step = (target_gain - state.current_gain) / frames as f32;
        let phase_delta = (safe_target_offset - state.current_phase_offset + TAU * 0.5)
            .rem_euclid(TAU) - TAU * 0.5;
        let phase_step = phase_delta / frames as f32;

        for i in 0..frames {
            state.current_gain = (state.current_gain + gain_step).clamp(0.0, 1.0);
            state.current_phase_offset += phase_step;
            state.current_phase_offset = (state.current_phase_offset + TAU).rem_euclid(TAU);
            let offset_steps = state.current_phase_offset as f64 * TABLE_SIZE as f64 / TAU as f64;
            let read_phase = (state.phase + offset_steps).rem_euclid(TABLE_SIZE as f64);
            let index = read_phase as usize;
            let next = (index + 1) & (TABLE_SIZE - 1);
            let frac = (read_phase - index as f64) as f32;
            let base_cos = state.cosine[index] + (state.cosine[next] - state.cosine[index]) * frac;
            let base_sin = state.sine[index] + (state.sine[next] - state.sine[index]) * frac;
            let cos_ref = base_cos * state.current_gain;
            let sin_ref = base_sin * state.current_gain;

            let y = (state.weights[0] * cos_ref + state.weights[1] * sin_ref)
                .clamp(-MAX_OUTPUT, MAX_OUTPUT);
            output[i] = if y.is_finite() { y } else { 0.0 };

            state.history_cos[state.history_head] = cos_ref;
            state.history_sin[state.history_head] = sin_ref;
            let delayed = (state.history_head + PATH_TAPS - path_delay) % PATH_TAPS;
            let filtered_cos = state.history_cos[delayed];
            let filtered_sin = state.history_sin[delayed];
            state.history_head = (state.history_head + 1) % PATH_TAPS;

            let error = if input[i].is_finite() { input[i] } else { 0.0 };
            let power = filtered_cos * filtered_cos + filtered_sin * filtered_sin + EPSILON;
            let mu = state.step_size / power;
            let next_cos = 0.99999 * state.weights[0] - mu * error * filtered_cos;
            let next_sin = 0.99999 * state.weights[1] - mu * error * filtered_sin;
            state.weights[0] = if next_cos.is_finite() { next_cos.clamp(-2.0, 2.0) } else { 0.0 };
            state.weights[1] = if next_sin.is_finite() { next_sin.clamp(-2.0, 2.0) } else { 0.0 };
            state.phase = (state.phase + increment).rem_euclid(TABLE_SIZE as f64);
        }
        output[frames..].fill(0.0);
    }

    fn reset(&self) {
        // SAFETY: C++ calls reset only after the Oboe callback has stopped.
        let state = unsafe { &mut *self.state.get() };
        state.weights = [0.0; 2];
        state.history_cos.fill(0.0);
        state.history_sin.fill(0.0);
        state.history_head = 0;
        state.phase = 0.0;
    }
}

#[no_mangle]
pub extern "C" fn ah_dsp_create(sample_rate: f32) -> *mut Dsp {
    Box::into_raw(Box::new(Dsp::new(sample_rate)))
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_destroy(engine: *mut Dsp) {
    if !engine.is_null() {
        // SAFETY: caller passes a stopped engine returned by ah_dsp_create exactly once.
        drop(unsafe { Box::from_raw(engine) });
    }
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_set_sample_rate(engine: *mut Dsp, sample_rate: f32) {
    if let Some(engine) = unsafe { engine.as_ref() } {
        if sample_rate.is_finite() && (8_000.0..=192_000.0).contains(&sample_rate) {
            engine.params.sample_rate_bits.store(sample_rate.to_bits(), Ordering::Relaxed);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_set_path_delay(engine: *mut Dsp, delay_samples: u32) {
    if let Some(engine) = unsafe { engine.as_ref() } {
        engine.params.path_delay_bits.store(delay_samples.min((PATH_TAPS - 1) as u32), Ordering::Relaxed);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_set_frequency(engine: *mut Dsp, hz: f32) {
    if let Some(engine) = unsafe { engine.as_ref() } {
        engine.params.frequency_bits.store(hz.to_bits(), Ordering::Relaxed);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_set_parameters(engine: *mut Dsp, gain_percent: f32, phase_degrees: f32) {
    if let Some(engine) = unsafe { engine.as_ref() } {
        let gain = if gain_percent.is_finite() { gain_percent.clamp(0.0, 100.0) / 100.0 } else { 0.0 };
        let phase = if phase_degrees.is_finite() { phase_degrees.clamp(-360.0, 360.0) * TAU / 360.0 } else { 0.0 };
        engine.params.gain_bits.store(gain.to_bits(), Ordering::Relaxed);
        engine.params.phase_offset_bits.store(phase.to_bits(), Ordering::Relaxed);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_process(engine: *mut Dsp, input: *const f32, output: *mut f32, frames: usize) {
    if engine.is_null() || output.is_null() { return; }
    // SAFETY: caller supplies valid Oboe buffers for the callback frame count.
    let dsp = unsafe { &*engine };
    let out = unsafe { std::slice::from_raw_parts_mut(output, frames) };
    if input.is_null() { out.fill(0.0); return; }
    let inp = unsafe { std::slice::from_raw_parts(input, frames) };
    dsp.process(inp, out);
}

#[no_mangle]
pub unsafe extern "C" fn ah_dsp_reset(engine: *mut Dsp) {
    if let Some(engine) = unsafe { engine.as_ref() } { engine.reset(); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_finite_and_limited() {
        let dsp = Dsp::new(48_000.0);
        dsp.params.frequency_bits.store(120.0f32.to_bits(), Ordering::Relaxed);
        let input = vec![0.8; 4096];
        let mut output = vec![0.0; 4096];
        dsp.process(&input, &mut output);
        assert!(output.iter().all(|v| v.is_finite() && v.abs() <= MAX_OUTPUT));
    }

    #[test]
    fn invalid_frequency_and_parameters_do_not_hang() {
        let dsp = Dsp::new(48_000.0);
        dsp.params.frequency_bits.store(f32::INFINITY.to_bits(), Ordering::Relaxed);
        dsp.params.phase_offset_bits.store(f32::NAN.to_bits(), Ordering::Relaxed);
        let mut output = [0.0; 64];
        dsp.process(&[0.0; 64], &mut output);
        assert!(output.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn output_tail_is_silenced_when_buffers_differ() {
        let dsp = Dsp::new(48_000.0);
        let mut output = [9.0; 8];
        dsp.process(&[0.0; 3], &mut output);
        assert_eq!(&output[3..], &[0.0; 5]);
    }

    #[test]
    fn reset_clears_adaptive_state_and_delay_line() {
        let dsp = Dsp::new(48_000.0);
        unsafe {
            let state = &mut *dsp.state.get();
            state.weights = [1.0, -1.0];
            state.history_cos.fill(0.5);
        }
        dsp.reset();
        unsafe {
            let state = &*dsp.state.get();
            assert_eq!(state.weights, [0.0; 2]);
            assert!(state.history_cos.iter().all(|v| *v == 0.0));
        }
    }

    #[test]
    fn extreme_input_cannot_poison_adaptive_weights() {
        let dsp = Dsp::new(48_000.0);
        dsp.params.frequency_bits.store(100.0f32.to_bits(), Ordering::Relaxed);
        let input = [f32::MAX; 2048];
        let mut output = [0.0; 2048];
        dsp.process(&input, &mut output);
        let state = unsafe { &*dsp.state.get() };
        assert!(state.weights.iter().all(|v| v.is_finite()));
        assert!(output.iter().all(|v| v.is_finite() && v.abs() <= MAX_OUTPUT));
    }

    #[test]
    fn narrowband_controller_reduces_a_delayed_tone_in_simulation() {
        let dsp = Dsp::new(48_000.0);
        dsp.params.frequency_bits.store(120.0f32.to_bits(), Ordering::Relaxed);
        let total = 96_000usize;
        let block = 64usize;
        let mut physical_output_history = [0.0f32; PATH_TAPS];
        let mut input = [0.0f32; 64];
        let mut output = [0.0f32; 64];
        let mut squared_error = Vec::with_capacity(total);

        for start in (0..total).step_by(block) {
            for i in 0..block {
                let n = start + i;
                let desired = 0.1 * (TAU * 120.0 * n as f32 / 48_000.0).sin();
                let delayed_output = if n >= DEFAULT_DELAY {
                    physical_output_history[(n - DEFAULT_DELAY) % PATH_TAPS]
                } else { 0.0 };
                input[i] = desired + delayed_output;
            }
            dsp.process(&input, &mut output);
            for i in 0..block {
                let n = start + i;
                squared_error.push(input[i] * input[i]);
                physical_output_history[n % PATH_TAPS] = output[i];
            }
        }

        let first_half = squared_error[..total / 2].iter().sum::<f32>() / (total / 2) as f32;
        let second_half = squared_error[total / 2..].iter().sum::<f32>() / (total / 2) as f32;
        assert!(second_half < first_half * 0.2, "error did not converge: {first_half} -> {second_half}");
    }

    #[test]
    fn extreme_frequency_keeps_phase_finite_and_bounded() {
        let dsp = Dsp::new(48_000.0);
        dsp.params.frequency_bits.store(1.0e30f32.to_bits(), Ordering::Relaxed);
        let mut output = [0.0; 1000];
        dsp.process(&[0.0; 1000], &mut output);
        let phase = unsafe { (&*dsp.state.get()).phase };
        assert!(phase.is_finite() && (0.0..TABLE_SIZE as f64).contains(&phase));
    }
}
