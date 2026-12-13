package com.camcraft.service

import android.content.Context
import android.graphics.SurfaceTexture
import com.camcraft.capture.CameraController
import com.camcraft.i18n.AppLang
import com.camcraft.network.CamCraftServer
import com.camcraft.protocol.CamCraftCrypto
import com.camcraft.protocol.CameraDescriptor
import com.camcraft.protocol.StreamSettings
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * Coordinador compartido entre `MainActivity` y `StreamingForegroundService`.
 * Mantiene el estado sincronizado bidireccionalmente (Móvil <-> PC), persiste la configuración
 * local en SharedPreferences y permite activar/desactivar el visor sin cortar H.264.
 */
object CamCraftSession {

    private var appContext: Context? = null
    private var prefsLoaded = false
    private var cameraController: CameraController? = null
    private var server: CamCraftServer? = null

    @Volatile
    private var customizedLocallyBeforeConnect = false

    private val _isServerRunning = MutableStateFlow(false)
    val isServerRunning = _isServerRunning.asStateFlow()

    private val _connectedPeer = MutableStateFlow<String?>(null)
    val connectedPeer = _connectedPeer.asStateFlow()

    private val _availableCameras = MutableStateFlow<List<CameraDescriptor>>(emptyList())
    val availableCameras = _availableCameras.asStateFlow()

    private val _settings = MutableStateFlow(StreamSettings())
    val settings = _settings.asStateFlow()

    private val _previewEnabled = MutableStateFlow(true)
    val previewEnabled = _previewEnabled.asStateFlow()

    private val _gridEnabled = MutableStateFlow(false)
    val gridEnabled = _gridEnabled.asStateFlow()

    private val _levelEnabled = MutableStateFlow(false)
    val levelEnabled = _levelEnabled.asStateFlow()

    private val _language = MutableStateFlow(AppLang.detectSystem())
    val language = _language.asStateFlow()

    private val _pairingPin = MutableStateFlow("000000")
    val pairingPin = _pairingPin.asStateFlow()

    private val _usbOnlyMode = MutableStateFlow(false)
    val usbOnlyMode = _usbOnlyMode.asStateFlow()

    private var peerChangedCallback: ((String?) -> Unit)? = null

    @Synchronized
    fun ensureInitialized(context: Context): CameraController {
        val ctx = context.applicationContext
        appContext = ctx
        if (!prefsLoaded) {
            _language.value = CamCraftPreferences.loadLanguage(ctx)
            _previewEnabled.value = CamCraftPreferences.loadPreviewEnabled(ctx)
            _gridEnabled.value = CamCraftPreferences.loadGridEnabled(ctx)
            _levelEnabled.value = CamCraftPreferences.loadLevelEnabled(ctx)
            _settings.value = CamCraftPreferences.loadSettings(ctx)
            _pairingPin.value = CamCraftPreferences.loadOrCreatePin(ctx)
            _usbOnlyMode.value = CamCraftPreferences.loadUsbOnlyMode(ctx)
            prefsLoaded = true
        }
        var ctrl = cameraController
        if (ctrl == null) {
            ctrl = CameraController(ctx) { payload, flags, ptsUs ->
                server?.sendEncodedVideoPacket(payload, flags, ptsUs)
            }
            cameraController = ctrl
        }
        refreshCameras()
        return ctrl
    }

    fun setLanguage(context: Context, lang: AppLang) {
        ensureInitialized(context)
        _language.value = lang
        CamCraftPreferences.saveLanguage(context, lang)
    }

    fun setGridEnabled(context: Context, enabled: Boolean) {
        ensureInitialized(context)
        _gridEnabled.value = enabled
        CamCraftPreferences.saveGridEnabled(context, enabled)
    }

    fun setLevelEnabled(context: Context, enabled: Boolean) {
        ensureInitialized(context)
        _levelEnabled.value = enabled
        CamCraftPreferences.saveLevelEnabled(context, enabled)
    }

    fun regeneratePin(context: Context) {
        ensureInitialized(context)
        val fresh = CamCraftCrypto.generateRandomPin()
        _pairingPin.value = fresh
        CamCraftPreferences.savePin(context, fresh)
    }

    @Synchronized
    fun setUsbOnlyMode(context: Context, usbOnly: Boolean) {
        ensureInitialized(context)
        if (_usbOnlyMode.value == usbOnly) return
        _usbOnlyMode.value = usbOnly
        CamCraftPreferences.saveUsbOnlyMode(context, usbOnly)
        // Si el servidor está encendido, reiniciar el ServerSocket en la nueva interfaz (127.0.0.1 vs 0.0.0.0)
        if (_isServerRunning.value) {
            val cb = peerChangedCallback ?: {}
            stopServer()
            startServer(context, cb)
        }
    }

    fun refreshCameras() {
        val list = cameraController?.enumerateCameras().orEmpty()
        if (list.isNotEmpty()) {
            _availableCameras.value = list
        }
    }

    @Synchronized
    fun startServer(
        context: Context,
        onPeerChanged: (String?) -> Unit
    ): Boolean {
        val ctrl = ensureInitialized(context)
        peerChangedCallback = onPeerChanged
        if (_isServerRunning.value && server != null) return true

        val srv = CamCraftServer(
            context = context.applicationContext,
            cameraController = ctrl,
            usbOnly = _usbOnlyMode.value,
            pinProvider = { _pairingPin.value },
            onClientStateChanged = { peer ->
                _connectedPeer.value = peer
                onPeerChanged(peer)
            },
            onSettingsReceivedFromPc = { pcSettings, isInitialHandshake ->
                handleSettingsFromPc(pcSettings, isInitialHandshake)
            }
        )

        srv.setAudioEnabled(_settings.value.audioEnabled)
        if (!srv.start()) {
            return false
        }
        server = srv
        _isServerRunning.value = true
        return true
    }

    @Synchronized
    fun stopServer() {
        server?.stop()
        server = null
        _connectedPeer.value = null
        _isServerRunning.value = false
        if (!_previewEnabled.value) {
            cameraController?.releaseAll()
            cameraController = null
        }
    }

    fun setPreviewEnabled(context: Context, enabled: Boolean) {
        ensureInitialized(context)
        _previewEnabled.value = enabled
        CamCraftPreferences.savePreviewEnabled(context, enabled)
        if (!enabled) {
            cameraController?.setPreviewSurfaceTexture(null)
            if (!_isServerRunning.value) {
                cameraController?.releaseAll()
                cameraController = null
            }
        }
    }

    fun attachPreviewSurfaceTexture(context: Context, surfaceTexture: SurfaceTexture?) {
        if (surfaceTexture == null) {
            cameraController?.setPreviewSurfaceTexture(null)
            return
        }
        if (!_previewEnabled.value) return
        val ctrl = ensureInitialized(context)
        ctrl.applySettings(_settings.value, enableStreamingIfrequested = false)
        ctrl.setPreviewSurfaceTexture(surfaceTexture)
    }

    fun updateSettingsFromPhone(context: Context, newSettings: StreamSettings) {
        val ctrl = ensureInitialized(context)
        val camHasFlash = _availableCameras.value
            .firstOrNull { it.id == newSettings.cameraId }
            ?.hasFlash ?: true
        val maxZoom = (_availableCameras.value
            .firstOrNull { it.id == newSettings.cameraId }
            ?.maxZoom ?: 8.0f).coerceAtLeast(1.0f)

        val sanitized = newSettings.copy(
            torch = if (camHasFlash) newSettings.torch else false,
            zoom = newSettings.zoom.coerceIn(1.0f, maxZoom)
        )

        if (_connectedPeer.value == null) {
            customizedLocallyBeforeConnect = true
        }

        _settings.value = sanitized
        CamCraftPreferences.saveSettings(context, sanitized)
        server?.setAudioEnabled(sanitized.audioEnabled)
        ctrl.applySettings(sanitized, enableStreamingIfrequested = false)
        server?.sendSettingsToPc(sanitized)
    }

    fun switchNextCameraFromPhone(context: Context) {
        val cams = _availableCameras.value
        if (cams.size < 2) return
        val curIdx = cams.indexOfFirst { it.id == _settings.value.cameraId }
        val nextCam = cams[(curIdx + 1) % cams.size]
        updateSettingsFromPhone(context, _settings.value.copy(cameraId = nextCam.id))
    }

    fun triggerAutofocus() {
        cameraController?.triggerAutofocus()
    }

    private fun handleSettingsFromPc(
        pcSettings: StreamSettings,
        isInitialHandshake: Boolean
    ): StreamSettings {
        val effective = if (isInitialHandshake && customizedLocallyBeforeConnect) {
            customizedLocallyBeforeConnect = false
            _settings.value
        } else {
            _settings.value = pcSettings
            appContext?.let { CamCraftPreferences.saveSettings(it, pcSettings) }
            pcSettings
        }
        cameraController?.applySettings(effective, enableStreamingIfrequested = true)
        return effective
    }
}
