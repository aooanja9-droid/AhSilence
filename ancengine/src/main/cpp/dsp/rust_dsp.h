#pragma once
#include <cstddef>
extern "C" {
struct Dsp;
Dsp *ah_dsp_create(float sample_rate);
void ah_dsp_destroy(Dsp *engine);
void ah_dsp_set_sample_rate(Dsp *engine, float sample_rate);
void ah_dsp_set_path_delay(Dsp *engine, unsigned int delay_samples);
void ah_dsp_set_frequency(Dsp *engine, float hz);
void ah_dsp_set_parameters(Dsp *engine, float gain_percent, float phase_degrees);
void ah_dsp_process(Dsp *engine, const float *input, float *output, std::size_t frames);
void ah_dsp_reset(Dsp *engine);
}
