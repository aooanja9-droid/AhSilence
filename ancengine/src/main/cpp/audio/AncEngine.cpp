#include "AncEngine.h"

#include <algorithm>
#include <android/log.h>
#include "../dsp/rust_dsp.h"

#define TAG "AhSilence-Native"
#define LOGE(...) __android_log_print(ANDROID_LOG_ERROR, TAG, __VA_ARGS__)
#define LOGI(...) __android_log_print(ANDROID_LOG_INFO, TAG, __VA_ARGS__)

namespace anc::audio {

AncEngine::AncEngine(int32_t preferredSampleRate)
        : mPreferredSampleRate(preferredSampleRate),
          mDsp(ah_dsp_create(static_cast<float>(preferredSampleRate))) {}

AncEngine::~AncEngine() {
    stop();
    ah_dsp_destroy(mDsp);
    mDsp = nullptr;
}

oboe::Result AncEngine::start() {
    std::lock_guard<std::mutex> lifecycleLock(mLifecycleMutex);
    if (mIsRunning.load(std::memory_order_acquire)) return oboe::Result::OK;
    if (!mDsp) return oboe::Result::ErrorInternal;

    oboe::AudioStreamBuilder outBuilder;
    outBuilder.setDirection(oboe::Direction::Output)
            ->setPerformanceMode(oboe::PerformanceMode::LowLatency)
            ->setSharingMode(oboe::SharingMode::Exclusive)
            ->setFormat(oboe::AudioFormat::Float)
            ->setChannelCount(oboe::ChannelCount::Mono)
            ->setSampleRate(mPreferredSampleRate)
            ->setDataCallback(this)
            ->setErrorCallback(this);

    oboe::Result result = outBuilder.openStream(mOutputStream);
    if (result != oboe::Result::OK) {
        LOGE("Exclusive output unavailable (%s); retrying shared mode", oboe::convertToText(result));
        outBuilder.setSharingMode(oboe::SharingMode::Shared);
        result = outBuilder.openStream(mOutputStream);
    }
    if (result != oboe::Result::OK) {
        LOGE("Unable to open output stream: %s", oboe::convertToText(result));
        return result;
    }

    setOutputStream(mOutputStream.get());
    mActualSampleRate = mOutputStream->getSampleRate();
    ah_dsp_set_sample_rate(mDsp, static_cast<float>(mActualSampleRate));

    oboe::AudioStreamBuilder inBuilder;
    inBuilder.setDirection(oboe::Direction::Input)
            ->setPerformanceMode(oboe::PerformanceMode::LowLatency)
            ->setSharingMode(oboe::SharingMode::Exclusive)
            ->setFormat(oboe::AudioFormat::Float)
            ->setChannelCount(oboe::ChannelCount::Mono)
            ->setSampleRate(mActualSampleRate)
            ->setBufferCapacityInFrames(mOutputStream->getBufferCapacityInFrames() * 2);

    result = inBuilder.openStream(mInputStream);
    if (result != oboe::Result::OK) {
        LOGE("Exclusive input unavailable (%s); retrying shared mode", oboe::convertToText(result));
        inBuilder.setSharingMode(oboe::SharingMode::Shared);
        result = inBuilder.openStream(mInputStream);
    }
    if (result != oboe::Result::OK) {
        LOGE("Unable to open input stream: %s", oboe::convertToText(result));
        setOutputStream(nullptr);
        mOutputStream->close();
        mOutputStream.reset();
        return result;
    }

    setInputStream(mInputStream.get());

    // Estimate the digital round-trip delay from the negotiated input/output buffers.
    // This replaces a fixed delay guess; acoustic response still varies by device and route.
    const int32_t outputBufferFrames = mOutputStream->getBufferSizeInFrames();
    const int32_t inputBufferFrames = mInputStream->getBufferSizeInFrames();
    int32_t estimatedDelay = outputBufferFrames + inputBufferFrames;
    if (estimatedDelay <= 0) estimatedDelay = 200;
    estimatedDelay = std::clamp(estimatedDelay, 1, 511);
    ah_dsp_set_path_delay(mDsp, static_cast<unsigned int>(estimatedDelay));
    LOGI("Estimated secondary-path buffer delay: %d frames", estimatedDelay);

    mIsRunning.store(true, std::memory_order_release);
    result = oboe::FullDuplexStream::start();
    if (result != oboe::Result::OK) {
        LOGE("Unable to start duplex audio: %s", oboe::convertToText(result));
        mIsRunning.store(false, std::memory_order_release);
        setOutputStream(nullptr);
        setInputStream(nullptr);
        mInputStream->close();
        mInputStream.reset();
        mOutputStream->close();
        mOutputStream.reset();
        return result;
    }

    LOGI("Rust DSP + Oboe engine started @ %d Hz", mActualSampleRate);
    return oboe::Result::OK;
}

oboe::Result AncEngine::stop() {
    std::lock_guard<std::mutex> lifecycleLock(mLifecycleMutex);
    const bool wasRunning = mIsRunning.exchange(false, std::memory_order_acq_rel);
    oboe::Result result = oboe::Result::OK;
    if (wasRunning) result = oboe::FullDuplexStream::stop();

    setOutputStream(nullptr);
    setInputStream(nullptr);
    if (mInputStream) {
        mInputStream->close();
        mInputStream.reset();
    }
    if (mOutputStream) {
        mOutputStream->close();
        mOutputStream.reset();
    }
    if (mDsp) ah_dsp_reset(mDsp);
    return result;
}

void AncEngine::setTargetFrequency(float frequencyHz) noexcept {
    if (mDsp) ah_dsp_set_frequency(mDsp, frequencyHz);
}

void AncEngine::updateParameters(float gainPercent, float phaseDegrees) noexcept {
    if (mDsp) ah_dsp_set_parameters(mDsp, gainPercent, phaseDegrees);
}

oboe::DataCallbackResult AncEngine::onBothStreamsReady(
        const void *inputData, int numInputFrames,
        void *outputData, int numOutputFrames) {
    auto *out = static_cast<float *>(outputData);
    const auto *in = static_cast<const float *>(inputData);
    if (!out || numOutputFrames <= 0) return oboe::DataCallbackResult::Stop;

    const int frames = std::min(numInputFrames, numOutputFrames);
    if (!in || !mDsp || frames <= 0) {
        std::fill(out, out + numOutputFrames, 0.0f);
    } else {
        ah_dsp_process(mDsp, in, out, static_cast<std::size_t>(frames));
        std::fill(out + frames, out + numOutputFrames, 0.0f);
    }

    return mIsRunning.load(std::memory_order_acquire)
            ? oboe::DataCallbackResult::Continue
            : oboe::DataCallbackResult::Stop;
}

void AncEngine::onErrorAfterClose(oboe::AudioStream *stream, oboe::Result error) {
    if (stream) {
        LOGE("Audio stream closed after error: %s; direction=%d",
             oboe::convertToText(error), static_cast<int>(stream->getDirection()));
    } else {
        LOGE("Audio stream closed after error: %s", oboe::convertToText(error));
    }
    mIsRunning.store(false, std::memory_order_release);
}

} // namespace anc::audio
