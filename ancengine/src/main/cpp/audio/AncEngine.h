#pragma once

#include <oboe/Oboe.h>
#include <atomic>
#include <cstdint>
#include <memory>
#include <mutex>

#include "../dsp/rust_dsp.h"

namespace anc::audio {

class AncEngine : public oboe::FullDuplexStream, public oboe::AudioStreamErrorCallback {
public:
    explicit AncEngine(int32_t preferredSampleRate);
    ~AncEngine() override;

    AncEngine(const AncEngine &) = delete;
    AncEngine &operator=(const AncEngine &) = delete;

    oboe::Result start() override;
    oboe::Result stop() override;
    bool isRunning() const noexcept { return mIsRunning.load(std::memory_order_acquire); }
    void setTargetFrequency(float frequencyHz) noexcept;
    void updateParameters(float gainPercent, float phaseDegrees) noexcept;

    oboe::DataCallbackResult onBothStreamsReady(
            const void *inputData, int numInputFrames,
            void *outputData, int numOutputFrames) override;
    void onErrorAfterClose(oboe::AudioStream *stream, oboe::Result error) override;

private:
    const int32_t mPreferredSampleRate;
    int32_t mActualSampleRate = 0;
    std::shared_ptr<oboe::AudioStream> mOutputStream;
    std::shared_ptr<oboe::AudioStream> mInputStream;
    Dsp *mDsp = nullptr;
    std::mutex mLifecycleMutex;
    std::atomic<bool> mIsRunning{false};
};

} // namespace anc::audio
