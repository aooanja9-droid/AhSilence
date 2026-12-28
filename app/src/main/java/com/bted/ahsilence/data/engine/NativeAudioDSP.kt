package com.bted.ahsilence.data.engine

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.SystemClock
import com.bted.ahsilence.core.logging.AppLogger
import com.bted.ahsilence.domain.port.AudioEngine
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * Adapter implementing [AudioEngine] by delegating the entire real-time hot
 * path (capture -> FxLMS adapt -> emit) to a native Oboe engine over JNI.
 *
 * Compared to the previous pure-Kotlin implementation, this class does
 * almost nothing itself. Its only two jobs are:
 *  1. A one-time coarse frequency estimate via FFT -- kept here in
 *     Kotlin/IO because it runs BEFORE the real-time loop starts and is
 *     not latency-critical.
 *  2. Marshalling UI parameter changes down to the native engine.
 * Every per-sample DSP operation now happens in Rust, driven directly by
 * Oboe's own high-priority audio callback thread -- there is no longer a
 * Kotlin coroutine in the hot path at all, which is what removes the
 * 20-50ms of JVM/AudioTrack scheduling latency this class used to have.
 *
 * NOTE: this adds a native lifecycle that the old class didn't have.
 * The foreground service owns the native lifecycle; the ViewModel must not release it.
 */
class NativeAudioDSP : AudioEngine {

    private companion object {
        init { System.loadLibrary("ancengine") }
    }

    // Requested/preferred rate -- Oboe negotiates the device's actual native
    // rate internally; ideally source this from
    // AudioManager.getProperty(PROPERTY_OUTPUT_SAMPLE_RATE) rather than a
    // hardcoded value, but correctness here doesn't depend on guessing right
    // since AncEngine re-queries the real negotiated rate after opening.
    private val preferredSampleRate = com.bted.ahsilence.core.constants.AudioConstants.SAMPLE_RATE
    private val fftBufferSize = com.bted.ahsilence.core.constants.AudioConstants.FFT_BUFFER_SIZE
    private var fftEngine = FastFourier(fftBufferSize, preferredSampleRate)

    @Volatile private var nativeHandle: Long = 0L
    private val engineMutex = Mutex()

    @SuppressLint("MissingPermission")
    override suspend fun captureAndAnalyzeEnv(durationSeconds: Int): Float = engineMutex.withLock {
        withContext(Dispatchers.IO) {
            ensureEngineCreated()
            val scanSeconds = durationSeconds.coerceIn(1, 30)
            val supportedCapture = listOf(preferredSampleRate, 44_100, 32_000, 16_000)
                .distinct()
                .firstNotNullOfOrNull { rate ->
                    try {
                        AudioRecord.getMinBufferSize(
                            rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT
                        ).takeIf { it > 0 }?.let { rate to it }
                    } catch (_: Exception) {
                        null
                    }
                }
            if (supportedCapture == null) {
                AppLogger.e("No supported microphone sample rate was found.")
                return@withContext 0f
            }
            val scanSampleRate = supportedCapture.first
            val minBufferSize = supportedCapture.second
            fftEngine = FastFourier(fftBufferSize, scanSampleRate)

            val record = try {
                AudioRecord(
                    MediaRecorder.AudioSource.MIC,
                    scanSampleRate,
                    AudioFormat.CHANNEL_IN_MONO,
                    AudioFormat.ENCODING_PCM_16BIT,
                    minBufferSize.coerceAtLeast(fftBufferSize * 2)
                )
            } catch (e: Exception) {
                AppLogger.e("Failed to create AudioRecord: ${e.message}")
                return@withContext 0f
            }

            if (record.state != AudioRecord.STATE_INITIALIZED) {
                AppLogger.e("AudioRecord is uninitialized. Check microphone permission and competing audio sessions.")
                record.release()
                return@withContext 0f
            }

            val readBuffer = ShortArray(fftBufferSize)
            var detectedFrequency = 0f
            var readFailed = false
            try {
                AppLogger.d("Engine: Mic engaged for room analysis (${scanSeconds} s)...")
                record.startRecording()
                val startTimeMs = SystemClock.elapsedRealtime()
                val totalDurationMs = scanSeconds * 1000L
                var zeroReadCount = 0

                while (!readFailed && SystemClock.elapsedRealtime() - startTimeMs < totalDurationMs) {
                    var read = 0
                    while (read < fftBufferSize) {
                        val result = record.read(readBuffer, read, fftBufferSize - read)
                        when {
                            result < 0 -> {
                                AppLogger.e("AudioRecord read failed with OS error code: $result")
                                readFailed = true
                                break
                            }
                            result == 0 -> {
                                zeroReadCount++
                                if (zeroReadCount > com.bted.ahsilence.core.constants.AudioConstants.ZERO_READ_ESCAPE_THRESHOLD) {
                                    AppLogger.e("AudioRecord repeatedly returned zero samples; ending scan.")
                                    readFailed = true
                                    break
                                }
                                Thread.sleep(2)
                            }
                            else -> {
                                read += result
                                zeroReadCount = 0
                            }
                        }
                    }
                    if (!readFailed && read == fftBufferSize) {
                        val estimate = fftEngine.extractDominantFrequency(readBuffer)
                        if (estimate > 0f) detectedFrequency = estimate
                    }
                }
            } catch (e: Exception) {
                AppLogger.e("Exception during audio capture: ${e.message}")
            } finally {
                try { if (record.recordingState == AudioRecord.RECORDSTATE_RECORDING) record.stop() } catch (_: Exception) {}
                try { record.release() } catch (_: Exception) {}
            }

            AppLogger.d("Engine: FFT complete. Handing ${detectedFrequency} Hz to the native tracker.")
            if (nativeHandle != 0L) nativeSetFrequency(nativeHandle, detectedFrequency)
            detectedFrequency
        }
    }

    override suspend fun startAntiNoiseEmission(): Boolean = engineMutex.withLock {
        withContext(Dispatchers.IO) {
            ensureEngineCreated()
            val started = nativeStart(nativeHandle)
            AppLogger.d("Engine: native Oboe/Rust DSP started = $started")
            started
        }
    }

    @Synchronized
    override fun isRunning(): Boolean = nativeHandle != 0L && nativeIsRunning(nativeHandle)

    @Synchronized
    override fun stop() {
        if (nativeHandle != 0L) nativeStop(nativeHandle)
    }

    @Synchronized
    override fun release() {
        if (nativeHandle != 0L) {
            nativeStop(nativeHandle)
            nativeDestroy(nativeHandle)
            nativeHandle = 0L
        }
    }

    @Synchronized
    private fun ensureEngineCreated() {
        if (nativeHandle == 0L) nativeHandle = nativeCreate(preferredSampleRate)
        check(nativeHandle != 0L) { "Native audio engine allocation failed" }
    }

    @Synchronized
    override fun updateParameters(amplitudePercentage: Float, phaseDegrees: Float) {
        if (nativeHandle != 0L) {
            nativeUpdateParameters(nativeHandle, amplitudePercentage, phaseDegrees)
        }
    }

    // --- JNI bridge -----------------------------------------------------
    private external fun nativeCreate(sampleRate: Int): Long
    private external fun nativeStart(handle: Long): Boolean
    private external fun nativeStop(handle: Long)
    private external fun nativeIsRunning(handle: Long): Boolean
    private external fun nativeSetFrequency(handle: Long, frequencyHz: Float)
    private external fun nativeUpdateParameters(handle: Long, gainPercent: Float, phaseDegrees: Float)
    private external fun nativeDestroy(handle: Long)
}
