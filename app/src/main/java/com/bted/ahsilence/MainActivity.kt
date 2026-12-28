package com.bted.ahsilence

import android.Manifest
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.core.content.ContextCompat
import com.bted.ahsilence.core.constants.AudioConstants
import com.bted.ahsilence.data.service.ActiveHumService
import com.bted.ahsilence.presentation.ControlViewModel
import com.bted.ahsilence.ui.screen.DashboardScreen
import com.bted.ahsilence.ui.theme.AhSilenceTheme

class MainActivity : ComponentActivity() {

    // Inject the ViewModel natively. No heavy third-party DI frameworks required.
    private val viewModel: ControlViewModel by viewModels()

    // ==========================================
    // 1. OS PERMISSION HANDLING
    // ==========================================

    // Asks the user for microphone and background notification access on first launch
    private val permissionLauncher = registerForActivityResult(
        ActivityResultContracts.RequestMultiplePermissions()
    ) { permissions ->
        val audioGranted = permissions[Manifest.permission.RECORD_AUDIO] ?: false
        if (!audioGranted) {
            viewModel.setPowerStatus(false)
        } else {
            viewModel.analyzeEnvironment()
        }
    }

    private val engineStateReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            val active = intent?.getBooleanExtra(AudioConstants.EXTRA_ENGINE_ACTIVE, false) ?: false
            engineStartPending = false
            viewModel.setPowerStatus(active)
        }
    }

    private var engineReceiverRegistered = false
    private var engineStartPending = false

    override fun onStart() {
        super.onStart()
        ContextCompat.registerReceiver(
            this,
            engineStateReceiver,
            IntentFilter(AudioConstants.ACTION_ENGINE_STATE),
            ContextCompat.RECEIVER_NOT_EXPORTED
        )
        engineReceiverRegistered = true
    }

    override fun onStop() {
        if (engineReceiverRegistered) {
            unregisterReceiver(engineStateReceiver)
            engineReceiverRegistered = false
        }
        super.onStop()
    }

    // ==========================================
    // 2. LIFECYCLE ENTRY POINT
    // ==========================================

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        requestRequiredPermissions()

        setContent {
            // Wraps the app in your strict OLED-Black / Neon Amber aesthetic
            AhSilenceTheme {

                // Observe the pure Kotlin StateFlow at 120fps
                val uiState by viewModel.state.collectAsState()

                // Render the "Dumb" UI
                DashboardScreen(
                    state = uiState,
                    onPhaseChanged = { newPhase -> viewModel.updatePhase(newPhase) },
                    onAmplitudeChanged = { newAmp -> viewModel.updateAmplitude(newAmp) },
                    onTogglePower = { onPowerToggle() }
                )
            }
        }
    }

    // ==========================================
    // 3. OS SERVICE BRIDGING
    // ==========================================

    /**
     * Fires the intent to ignite the Foreground Service, putting the OS shield up
     * so Android doesn't kill your DSP loop.
     */
    private fun onPowerToggle() {
        if (engineStartPending || viewModel.state.value.isEmitting) {
            engineStartPending = false
            stopAcousticService()
            viewModel.setPowerStatus(false)
            return
        }

        if (ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestRequiredPermissions()
            return
        }
        engineStartPending = true
        startAcousticService()
    }

    private fun startAcousticService() {
        val intent = Intent(this, ActiveHumService::class.java).apply {
            action = AudioConstants.ACTION_START
        }

        // Android O+ requires startForegroundService to guarantee the notification displays
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                startForegroundService(intent)
            } else {
                startService(intent)
            }
        } catch (_: SecurityException) {
            engineStartPending = false
            viewModel.setPowerStatus(false)
        } catch (_: IllegalStateException) {
            engineStartPending = false
            viewModel.setPowerStatus(false)
        }
    }

    /**
     * Safely tears down the OS shield and destroys the service.
     */
    private fun stopAcousticService() {
        val intent = Intent(this, ActiveHumService::class.java).apply {
            action = AudioConstants.ACTION_STOP
        }
        startService(intent)
    }

    private fun requestRequiredPermissions() {
        val permissionsToRequest = mutableListOf(Manifest.permission.RECORD_AUDIO)

        // API 33+ strictly requires explicit permission to post the Foreground Service notification
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            permissionsToRequest.add(Manifest.permission.POST_NOTIFICATIONS)
        }

        val missingPermissions = permissionsToRequest.filter {
            ContextCompat.checkSelfPermission(this, it) != PackageManager.PERMISSION_GRANTED
        }

        if (missingPermissions.isNotEmpty()) {
            permissionLauncher.launch(missingPermissions.toTypedArray())
        }
    }
}