package com.camcraft.service

import android.content.Context
import com.camcraft.i18n.AppLang
import com.camcraft.protocol.CamCraftCrypto
import com.camcraft.protocol.StreamSettings

/**
 * Persistencia local de la configuración de CamCraft en Android mediante SharedPreferences.
 */
object CamCraftPreferences {
    private const val PREFS_NAME = "camcraft_prefs"

    private const val KEY_LANGUAGE = "language"
    private const val KEY_PREVIEW_ENABLED = "preview_enabled"
    private const val KEY_GRID_ENABLED = "grid_enabled"
    private const val KEY_LEVEL_ENABLED = "level_enabled"
    private const val KEY_PAIRING_PIN = "pairing_pin"
    private const val KEY_USB_ONLY_MODE = "usb_only_mode"
    private const val KEY_CAMERA_ID = "camera_id"
    private const val KEY_WIDTH = "width"
    private const val KEY_HEIGHT = "height"
    private const val KEY_FPS = "fps"
    private const val KEY_BITRATE_KBPS = "bitrate_kbps"
    private const val KEY_ZOOM = "zoom"
    private const val KEY_AUTO_FOCUS = "auto_focus"
    private const val KEY_EXPOSURE_EV = "exposure_ev"
    private const val KEY_ROTATION_DEG = "rotation_deg"
    private const val KEY_MIRROR_H = "mirror_horizontal"
    private const val KEY_MIRROR_V = "mirror_vertical"
    private const val KEY_AUDIO_ENABLED = "audio_enabled"
    private const val KEY_WHITE_BALANCE = "white_balance"
    private const val KEY_VIDEO_STABILIZATION = "video_stabilization"

    private fun prefs(context: Context) =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    fun loadLanguage(context: Context): AppLang {
        val code = prefs(context).getString(KEY_LANGUAGE, null)
        return AppLang.fromCode(code)
    }

    fun saveLanguage(context: Context, lang: AppLang) {
        prefs(context).edit().putString(KEY_LANGUAGE, lang.code).apply()
    }

    fun loadPreviewEnabled(context: Context): Boolean {
        return prefs(context).getBoolean(KEY_PREVIEW_ENABLED, true)
    }

    fun savePreviewEnabled(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_PREVIEW_ENABLED, enabled).apply()
    }

    fun loadGridEnabled(context: Context): Boolean {
        return prefs(context).getBoolean(KEY_GRID_ENABLED, false)
    }

    fun saveGridEnabled(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_GRID_ENABLED, enabled).apply()
    }

    fun loadLevelEnabled(context: Context): Boolean {
        return prefs(context).getBoolean(KEY_LEVEL_ENABLED, false)
    }

    fun saveLevelEnabled(context: Context, enabled: Boolean) {
        prefs(context).edit().putBoolean(KEY_LEVEL_ENABLED, enabled).apply()
    }

    fun loadOrCreatePin(context: Context): String {
        val existing = prefs(context).getString(KEY_PAIRING_PIN, null)?.trim()
        if (!existing.isNullOrEmpty() && existing.length == 6 && existing.all { it.isDigit() }) {
            return existing
        }
        val fresh = CamCraftCrypto.generateRandomPin()
        savePin(context, fresh)
        return fresh
    }

    fun savePin(context: Context, pin: String) {
        prefs(context).edit().putString(KEY_PAIRING_PIN, pin).apply()
    }

    fun loadUsbOnlyMode(context: Context): Boolean {
        return prefs(context).getBoolean(KEY_USB_ONLY_MODE, false)
    }

    fun saveUsbOnlyMode(context: Context, usbOnly: Boolean) {
        prefs(context).edit().putBoolean(KEY_USB_ONLY_MODE, usbOnly).apply()
    }

    fun loadSettings(context: Context): StreamSettings {
        val p = prefs(context)
        val def = StreamSettings()
        val rot = p.getInt(KEY_ROTATION_DEG, def.rotationDeg)
        val safeRot = if (rot in listOf(0, 90, 180, 270)) rot else 0
        val zoom = p.getFloat(KEY_ZOOM, def.zoom).let { if (it.isFinite()) it.coerceIn(1.0f, 20.0f) else 1.0f }

        return StreamSettings(
            cameraId = p.getString(KEY_CAMERA_ID, def.cameraId)?.ifBlank { def.cameraId } ?: def.cameraId,
            width = p.getInt(KEY_WIDTH, def.width).coerceIn(160, 7680),
            height = p.getInt(KEY_HEIGHT, def.height).coerceIn(120, 4320),
            fps = p.getInt(KEY_FPS, def.fps).coerceIn(1, 120),
            bitrateKbps = p.getInt(KEY_BITRATE_KBPS, def.bitrateKbps).coerceIn(500, 50_000),
            zoom = zoom,
            // La linterna siempre arranca apagada al abrir la app por seguridad/batería
            torch = false,
            autoFocus = p.getBoolean(KEY_AUTO_FOCUS, def.autoFocus),
            exposureEv = p.getInt(KEY_EXPOSURE_EV, def.exposureEv).coerceIn(-4, 4),
            rotationDeg = safeRot,
            mirrorHorizontal = p.getBoolean(KEY_MIRROR_H, def.mirrorHorizontal),
            mirrorVertical = p.getBoolean(KEY_MIRROR_V, def.mirrorVertical),
            audioEnabled = p.getBoolean(KEY_AUDIO_ENABLED, def.audioEnabled),
            whiteBalance = p.getString(KEY_WHITE_BALANCE, def.whiteBalance) ?: def.whiteBalance,
            videoStabilization = p.getBoolean(KEY_VIDEO_STABILIZATION, def.videoStabilization)
        )
    }

    fun saveSettings(context: Context, settings: StreamSettings) {
        prefs(context).edit()
            .putString(KEY_CAMERA_ID, settings.cameraId)
            .putInt(KEY_WIDTH, settings.width)
            .putInt(KEY_HEIGHT, settings.height)
            .putInt(KEY_FPS, settings.fps)
            .putInt(KEY_BITRATE_KBPS, settings.bitrateKbps)
            .putFloat(KEY_ZOOM, settings.zoom)
            .putBoolean(KEY_AUTO_FOCUS, settings.autoFocus)
            .putInt(KEY_EXPOSURE_EV, settings.exposureEv)
            .putInt(KEY_ROTATION_DEG, settings.rotationDeg)
            .putBoolean(KEY_MIRROR_H, settings.mirrorHorizontal)
            .putBoolean(KEY_MIRROR_V, settings.mirrorVertical)
            .putBoolean(KEY_AUDIO_ENABLED, settings.audioEnabled)
            .putString(KEY_WHITE_BALANCE, settings.whiteBalance)
            .putBoolean(KEY_VIDEO_STABILIZATION, settings.videoStabilization)
            .apply()
    }
}
