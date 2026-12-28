package com.bted.ahsilence.data.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.PI
import kotlin.math.sin

class FastFourierTest {
    @Test
    fun detectsToneWithWindowAndSubBinInterpolation() {
        val sampleRate = 48_000
        val expectedHz = 440.0
        val samples = ShortArray(8192) { i ->
            (12_000.0 * sin(2.0 * PI * expectedHz * i / sampleRate)).toInt().toShort()
        }
        val detected = FastFourier(samples.size, sampleRate).extractDominantFrequency(samples)
        assertTrue("Expected 440 Hz, got $detected", kotlin.math.abs(detected - expectedHz) < 2.0)
    }

    @Test
    fun silenceDoesNotProduceRandomFrequency() {
        val detected = FastFourier(8192, 48_000).extractDominantFrequency(ShortArray(8192))
        assertEquals(0f, detected, 0f)
    }

    @Test(expected = IllegalArgumentException::class)
    fun rejectsShortPcmBuffer() {
        FastFourier(8192, 48_000).extractDominantFrequency(ShortArray(16))
    }
}
