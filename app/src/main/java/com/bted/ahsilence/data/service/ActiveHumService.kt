package com.bted.ahsilence.data.service

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import com.bted.ahsilence.core.constants.AudioConstants
import com.bted.ahsilence.core.di.AudioEngineLocator
import com.bted.ahsilence.domain.port.AudioEngine
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.withContext

class ActiveHumService : Service() {

    private val engine: AudioEngine = AudioEngineLocator.engine
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var startJob: Job? = null

    override fun onCreate() {
        super.onCreate()
        createNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            AudioConstants.ACTION_START -> {
                try {
                    startForegroundSafely()
                } catch (error: Exception) {
                    sendEngineState(false)
                    stopSelf(startId)
                    return START_NOT_STICKY
                }

                startJob?.cancel()
                startJob = serviceScope.launch {
                    val started = try {
                        engine.startAntiNoiseEmission()
                    } catch (_: Exception) {
                        false
                    }
                    sendEngineState(started)
                    if (started) {
                        while (isActive && engine.isRunning()) {
                            delay(400)
                        }
                        if (isActive) {
                            sendEngineState(false)
                            withContext(Dispatchers.Main) {
                                stopForeground(STOP_FOREGROUND_REMOVE)
                                stopSelf(startId)
                            }
                        }
                    } else {
                        withContext(Dispatchers.Main) {
                            stopForeground(STOP_FOREGROUND_REMOVE)
                            stopSelf(startId)
                        }
                    }
                }
            }

            AudioConstants.ACTION_UPDATE_PARAMS -> {
                val amplitude = intent.getFloatExtra(
                    AudioConstants.EXTRA_AMPLITUDE,
                    AudioConstants.DEFAULT_AMPLITUDE_PERCENT
                )
                val phase = intent.getFloatExtra(
                    AudioConstants.EXTRA_PHASE,
                    AudioConstants.DEFAULT_PHASE_DEGREES
                )
                engine.updateParameters(amplitude, phase)
            }

            AudioConstants.ACTION_STOP -> {
                startJob?.cancel()
                engine.stop()
                sendEngineState(false)
                stopForeground(STOP_FOREGROUND_REMOVE)
                stopSelf(startId)
            }
        }
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        startJob?.cancel()
        serviceScope.cancel()
        engine.stop()
        super.onDestroy()
    }

    private fun sendEngineState(active: Boolean) {
        val stateIntent = Intent(AudioConstants.ACTION_ENGINE_STATE)
            .setPackage(packageName)
            .putExtra(AudioConstants.EXTRA_ENGINE_ACTIVE, active)
        sendBroadcast(stateIntent)
    }

    private fun startForegroundSafely() {
        val notification = NotificationCompat.Builder(this, AudioConstants.NOTIFICATION_CHANNEL_ID)
            .setContentTitle(getString(com.bted.ahsilence.R.string.notification_title))
            .setContentText(getString(com.bted.ahsilence.R.string.notification_content))
            .setSmallIcon(android.R.drawable.ic_lock_silent_mode_off)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setOngoing(true)
            .build()

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                AudioConstants.NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE or
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
            )
        } else {
            startForeground(AudioConstants.NOTIFICATION_ID, notification)
        }
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                AudioConstants.NOTIFICATION_CHANNEL_ID,
                getString(com.bted.ahsilence.R.string.notification_channel_name),
                NotificationManager.IMPORTANCE_LOW
            ).apply { setShowBadge(false) }
            getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
        }
    }
}
