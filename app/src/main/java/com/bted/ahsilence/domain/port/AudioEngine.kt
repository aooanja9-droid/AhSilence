package com.bted.ahsilence.domain.port

interface AudioEngine {
    suspend fun captureAndAnalyzeEnv(durationSeconds: Int): Float
    suspend fun startAntiNoiseEmission(): Boolean
    fun updateParameters(amplitudePercentage: Float, phaseDegrees: Float)
    fun stop()
    fun isRunning(): Boolean
    fun release() {}
}
