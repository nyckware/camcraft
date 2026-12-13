package com.camcraft.capture

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Rect
import android.graphics.SurfaceTexture
import android.hardware.camera2.*
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import android.util.Range
import android.util.Size
import android.view.Surface
import com.camcraft.protocol.CamCraftProtocol
import com.camcraft.protocol.CameraDescriptor
import com.camcraft.protocol.StreamSettings
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs
import kotlin.math.roundToInt

class CameraController(
    context: Context,
    private val onEncodedPacket: (payload: ByteArray, flags: Int, ptsUs: Long) -> Unit
) {
    companion object {
        private const val TAG = "CamCraftCamera"
    }

    private val cameraManager = context.getSystemService(Context.CAMERA_SERVICE) as CameraManager

    private var cameraThread: HandlerThread? = null
    private var cameraHandler: Handler? = null

    private var sessionGeneration: Int = 0
    private var streamingEnabled: Boolean = false
    private var previewTexture: SurfaceTexture? = null
    private var localPreviewSurface: Surface? = null

    private var openedCameraId: String = ""
    private var activeWidth: Int = 0
    private var activeHeight: Int = 0
    private var activeFps: Int = 0

    private var currentSettings = StreamSettings()
    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var previewBuilder: CaptureRequest.Builder? = null

    private var encoder: MediaCodec? = null
    private var encoderSurface: Surface? = null
    private var drainFlag: AtomicBoolean? = null
    private var drainThread: Thread? = null

    @Volatile
    var measuredFps: Float = 0f
        private set

    @Volatile
    var measuredBitrateKbps: Int = 0
        private set

    @Synchronized
    private fun ensureThread(): Handler {
        var handler = cameraHandler
        if (handler == null) {
            val thread = HandlerThread("CamCraftCameraThread").also { it.start() }
            cameraThread = thread
            handler = Handler(thread.looper)
            cameraHandler = handler
        }
        return handler
    }

    fun enumerateCameras(): List<CameraDescriptor> {
        val list = mutableListOf<CameraDescriptor>()
        try {
            for (id in cameraManager.cameraIdList) {
                val chars = cameraManager.getCameraCharacteristics(id)
                val facingInt = chars.get(CameraCharacteristics.LENS_FACING)
                val (facing, label) = when (facingInt) {
                    CameraCharacteristics.LENS_FACING_FRONT -> "front" to "Frontal ($id)"
                    CameraCharacteristics.LENS_FACING_BACK -> "back" to "Trasera ($id)"
                    else -> "external" to "Externa ($id)"
                }
                val maxZoom =
                    chars.get(CameraCharacteristics.SCALER_AVAILABLE_MAX_DIGITAL_ZOOM) ?: 1.0f
                val hasFlash = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) ?: false
                val map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
                val sizes = map?.getOutputSizes(MediaCodec::class.java)
                    ?.map { "${it.width}x${it.height}" }
                    ?: listOf("1920x1080", "1280x720", "640x480")

                list.add(CameraDescriptor(id, label, facing, maxZoom, hasFlash, sizes))
            }
        } catch (e: Exception) {
            Log.w(TAG, "No se pudieron enumerar cámaras aún: ${e.message}")
        }
        return list
    }

    /**
     * Activa o desactiva el envío H.264 hacia la PC conectada.
     * Si la vista previa local está activa en el teléfono, mantiene la cámara abierta sin cortarla.
     */
    fun setStreamingEnabled(enabled: Boolean, settings: StreamSettings? = null) {
        val handler = ensureThread()
        handler.post {
            if (settings != null) {
                currentSettings = normalizeSettings(settings)
            }
            if (streamingEnabled == enabled && (cameraDevice != null || !shouldKeepCameraOpen())) {
                return@post
            }
            streamingEnabled = enabled
            reconcilePipelineOnCameraThread(forceEncoderRestart = false)
        }
    }

    /**
     * Si tras [delayMs] un cliente conectado no envió `apply_settings`, inicia el stream con valores actuales.
     */
    fun ensureStreamingAfterDelay(delayMs: Long = 250L) {
        val handler = ensureThread()
        handler.postDelayed({
            if (streamingEnabled && encoder == null) {
                reconcilePipelineOnCameraThread(forceEncoderRestart = true)
            }
        }, delayMs)
    }

    /**
     * Conecta o desconecta el `SurfaceTexture` del visor de la pantalla del teléfono en caliente,
     * sin reiniciar `MediaCodec` ni cortar el stream hacia la PC.
     */
    fun setPreviewSurfaceTexture(texture: SurfaceTexture?) {
        val handler = ensureThread()
        handler.post {
            if (previewTexture === texture) return@post

            releaseLocalPreviewSurface()
            previewTexture = texture
            if (texture != null) {
                val norm = normalizeSettings(currentSettings)
                currentSettings = norm
                try {
                    texture.setDefaultBufferSize(norm.width, norm.height)
                    localPreviewSurface = Surface(texture)
                } catch (e: Exception) {
                    Log.w(TAG, "Error creando Surface de vista previa: ${e.message}")
                    previewTexture = null
                    localPreviewSurface = null
                }
            }

            if (!shouldKeepCameraOpen()) {
                stopAllOnCameraThread()
            } else if (cameraDevice != null && openedCameraId == currentSettings.cameraId) {
                // La cámara ya está abierta: solo recreamos la CaptureSession añadiendo/quitando el visor
                createCaptureSessionOnOpenCamera(sessionGeneration)
            } else {
                reconcilePipelineOnCameraThread(forceEncoderRestart = false)
            }
        }
    }

    fun applySettings(newSettings: StreamSettings, enableStreamingIfrequested: Boolean = false) {
        val handler = ensureThread()
        handler.post {
            if (enableStreamingIfrequested) {
                streamingEnabled = true
            }
            val normalized = normalizeSettings(newSettings)
            val camChanged = normalized.cameraId != openedCameraId
            val resOrFpsChanged = normalized.width != activeWidth ||
                normalized.height != activeHeight ||
                normalized.fps != activeFps

            currentSettings = normalized

            if (!shouldKeepCameraOpen()) {
                // Solo guardar ajustes para cuando se inicie vista previa o streaming
                activeWidth = normalized.width
                activeHeight = normalized.height
                activeFps = normalized.fps
                openedCameraId = normalized.cameraId
                return@post
            }

            if (cameraDevice == null || camChanged || resOrFpsChanged) {
                reconcilePipelineOnCameraThread(forceEncoderRestart = resOrFpsChanged)
            } else {
                // Actualización en caliente (zoom, linterna, enfoque, exposición, bitrate)
                try {
                    encoder?.setParameters(Bundle().apply {
                        putInt(MediaCodec.PARAMETER_KEY_VIDEO_BITRATE, normalized.bitrateKbps * 1000)
                    })
                } catch (_: Exception) {
                }
                if (streamingEnabled && encoder == null) {
                    reconcilePipelineOnCameraThread(forceEncoderRestart = true)
                } else {
                    updateRepeatingRequestOnCameraThread(normalized)
                }
            }
        }
    }

    fun triggerAutofocus() {
        cameraHandler?.post {
            val session = captureSession ?: return@post
            val builder = previewBuilder ?: return@post
            val handler = cameraHandler ?: return@post
            try {
                builder.set(
                    CaptureRequest.CONTROL_AF_TRIGGER,
                    CameraMetadata.CONTROL_AF_TRIGGER_START
                )
                session.capture(builder.build(), null, handler)
                builder.set(
                    CaptureRequest.CONTROL_AF_TRIGGER,
                    CameraMetadata.CONTROL_AF_TRIGGER_IDLE
                )
            } catch (e: Exception) {
                Log.w(TAG, "Error en triggerAutofocus: ${e.message}")
            }
        }
    }

    fun requestKeyframe() {
        cameraHandler?.post {
            try {
                encoder?.setParameters(Bundle().apply {
                    putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0)
                })
            } catch (_: Exception) {
            }
        }
    }

    fun releaseAll() {
        val handler: Handler?
        val thread: HandlerThread?
        synchronized(this) {
            handler = cameraHandler
            thread = cameraThread
            cameraHandler = null
            cameraThread = null
        }
        if (handler != null) {
            val latch = CountDownLatch(1)
            handler.post {
                streamingEnabled = false
                previewTexture = null
                stopAllOnCameraThread()
                releaseLocalPreviewSurface()
                latch.countDown()
            }
            latch.await(1500, TimeUnit.MILLISECONDS)
        }
        thread?.quitSafely()
    }

    private fun shouldKeepCameraOpen(): Boolean {
        val previewValid = localPreviewSurface?.isValid == true
        return streamingEnabled || previewValid
    }

    private fun normalizeSettings(requested: StreamSettings): StreamSettings {
        val validCamId = resolveValidCameraId(requested.cameraId)
        val chosenSize = chooseBestResolution(validCamId, requested.width, requested.height)
        return requested.copy(
            cameraId = validCamId,
            width = chosenSize.width,
            height = chosenSize.height
        )
    }

    private fun reconcilePipelineOnCameraThread(forceEncoderRestart: Boolean) {
        val handler = cameraHandler ?: return
        val settings = normalizeSettings(currentSettings)
        currentSettings = settings

        if (!shouldKeepCameraOpen()) {
            stopAllOnCameraThread()
            return
        }

        val needNewCamera = cameraDevice == null || openedCameraId != settings.cameraId
        val dimsChanged = activeWidth != settings.width ||
            activeHeight != settings.height ||
            activeFps != settings.fps

        // Actualizar buffer de TextureView si cambió la resolución
        if (previewTexture != null && (dimsChanged || localPreviewSurface?.isValid != true)) {
            releaseLocalPreviewSurface()
            previewTexture?.let { tex ->
                try {
                    tex.setDefaultBufferSize(settings.width, settings.height)
                    localPreviewSurface = Surface(tex)
                } catch (_: Exception) {
                }
            }
        }

        // Gestionar MediaCodec según si hay cliente PC conectado
        if (streamingEnabled) {
            if (encoder == null || forceEncoderRestart || dimsChanged) {
                closeCaptureSessionOnly()
                stopEncoderOnly()
                if (!startEncoderOnly(settings)) {
                    return
                }
            }
        } else if (encoder != null) {
            closeCaptureSessionOnly()
            stopEncoderOnly()
            measuredFps = 0f
            measuredBitrateKbps = 0
        }

        activeWidth = settings.width
        activeHeight = settings.height
        activeFps = settings.fps

        if (needNewCamera) {
            closeCaptureSessionOnly()
            closeCameraDeviceOnly()
            sessionGeneration += 1
            openedCameraId = settings.cameraId
            openCameraOnCameraThread(settings.cameraId, handler, sessionGeneration)
        } else {
            createCaptureSessionOnOpenCamera(sessionGeneration)
        }
    }

    private fun startEncoderOnly(settings: StreamSettings): Boolean {
        val codec = try {
            createConfiguredAvcEncoder(settings)
        } catch (e: Exception) {
            Log.e(TAG, "Fallo iniciando MediaCodec AVC: ${e.message}", e)
            return false
        }
        val surface = codec.createInputSurface()
        codec.start()

        val running = AtomicBoolean(true)
        val worker = Thread(
            { drainEncoderLoop(codec, running) },
            "CamCraftH264Drain-${sessionGeneration + 1}"
        )
        worker.start()

        encoder = codec
        encoderSurface = surface
        drainFlag = running
        drainThread = worker
        return true
    }

    private fun resolveValidCameraId(preferredId: String): String {
        return try {
            val ids = cameraManager.cameraIdList
            if (ids.contains(preferredId)) preferredId else (ids.firstOrNull() ?: "0")
        } catch (_: Exception) {
            preferredId
        }
    }

    private fun chooseBestResolution(cameraId: String, reqW: Int, reqH: Int): Size {
        return try {
            val chars = cameraManager.getCameraCharacteristics(cameraId)
            val map = chars.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)
            val supported = map?.getOutputSizes(MediaCodec::class.java)
                ?.filter { it.width % 2 == 0 && it.height % 2 == 0 }
            if (supported.isNullOrEmpty()) {
                Size(reqW, reqH)
            } else {
                supported.minByOrNull { abs(it.width - reqW) + abs(it.height - reqH) }
                    ?: Size(reqW, reqH)
            }
        } catch (_: Exception) {
            Size(reqW, reqH)
        }
    }

    private fun chooseBestFpsRange(chars: CameraCharacteristics, targetFps: Int): Range<Int>? {
        val ranges = chars.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES)
            ?: return null
        if (ranges.isEmpty()) return null

        val exactUpper = ranges.filter { it.upper == targetFps }
        if (exactUpper.isNotEmpty()) {
            return exactUpper.maxByOrNull { it.lower }
        }
        return ranges.minByOrNull { abs(it.upper - targetFps) }
    }

    private fun createConfiguredAvcEncoder(settings: StreamSettings): MediaCodec {
        fun buildFormat(forceBaseline: Boolean): MediaFormat {
            return MediaFormat.createVideoFormat(
                MediaFormat.MIMETYPE_VIDEO_AVC,
                settings.width,
                settings.height
            ).apply {
                setInteger(
                    MediaFormat.KEY_COLOR_FORMAT,
                    MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface
                )
                setInteger(MediaFormat.KEY_BIT_RATE, settings.bitrateKbps * 1000)
                setInteger(MediaFormat.KEY_FRAME_RATE, settings.fps)
                setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                }
                if (forceBaseline) {
                    setInteger(
                        MediaFormat.KEY_PROFILE,
                        MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline
                    )
                    setInteger(
                        MediaFormat.KEY_LEVEL,
                        MediaCodecInfo.CodecProfileLevel.AVCLevel4
                    )
                }
            }
        }

        try {
            val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
            codec.configure(
                buildFormat(forceBaseline = true),
                null,
                null,
                MediaCodec.CONFIGURE_FLAG_ENCODE
            )
            return codec
        } catch (_: Exception) {
        }

        val fallback = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
        fallback.configure(
            buildFormat(forceBaseline = false),
            null,
            null,
            MediaCodec.CONFIGURE_FLAG_ENCODE
        )
        return fallback
    }

    private fun drainEncoderLoop(codec: MediaCodec, running: AtomicBoolean) {
        val bufferInfo = MediaCodec.BufferInfo()
        var frameCount = 0
        var byteCount = 0L
        var windowStartMs = System.currentTimeMillis()
        var cachedConfigBytes: ByteArray? = null

        while (running.get()) {
            val outIndex = try {
                codec.dequeueOutputBuffer(bufferInfo, 15_000)
            } catch (_: Exception) {
                break
            }

            if (outIndex >= 0) {
                val outBuf = try {
                    codec.getOutputBuffer(outIndex)
                } catch (_: Exception) {
                    break
                }
                if (outBuf != null && bufferInfo.size > 0) {
                    outBuf.position(bufferInfo.offset)
                    outBuf.limit(bufferInfo.offset + bufferInfo.size)
                    val raw = ByteArray(bufferInfo.size)
                    outBuf.get(raw)

                    val isConfig = (bufferInfo.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0
                    val isKey = (bufferInfo.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0

                    if (isConfig) {
                        cachedConfigBytes = raw
                        onEncodedPacket(
                            raw,
                            CamCraftProtocol.FLAG_CODEC_CONFIG,
                            bufferInfo.presentationTimeUs
                        )
                    } else {
                        val cfg = cachedConfigBytes
                        val (toSend, packetFlags) = if (isKey && cfg != null) {
                            (cfg + raw) to (CamCraftProtocol.FLAG_KEYFRAME or CamCraftProtocol.FLAG_CODEC_CONFIG)
                        } else {
                            raw to (if (isKey) CamCraftProtocol.FLAG_KEYFRAME else 0)
                        }
                        onEncodedPacket(toSend, packetFlags, bufferInfo.presentationTimeUs)
                        frameCount++
                        byteCount += toSend.size
                    }
                }
                try {
                    codec.releaseOutputBuffer(outIndex, false)
                } catch (_: Exception) {
                    break
                }
            }

            val now = System.currentTimeMillis()
            val elapsed = now - windowStartMs
            if (elapsed >= 1000L) {
                measuredFps = (frameCount * 1000f) / elapsed.toFloat()
                measuredBitrateKbps = ((byteCount * 8L) / elapsed).toInt()
                frameCount = 0
                byteCount = 0L
                windowStartMs = now
            }
        }
    }

    @SuppressLint("MissingPermission")
    private fun openCameraOnCameraThread(cameraId: String, handler: Handler, myGen: Int) {
        try {
            cameraManager.openCamera(cameraId, object : CameraDevice.StateCallback() {
                override fun onOpened(camera: CameraDevice) {
                    if (myGen != sessionGeneration || !shouldKeepCameraOpen()) {
                        camera.close()
                        return
                    }
                    cameraDevice = camera
                    createCaptureSessionOnOpenCamera(myGen)
                }

                override fun onDisconnected(camera: CameraDevice) {
                    camera.close()
                    if (cameraDevice === camera) {
                        cameraDevice = null
                    }
                }

                override fun onError(camera: CameraDevice, error: Int) {
                    Log.e(TAG, "CameraDevice onError=$error")
                    camera.close()
                    if (cameraDevice === camera) {
                        cameraDevice = null
                    }
                }
            }, handler)
        } catch (e: Exception) {
            Log.e(TAG, "Excepción al abrir cámara $cameraId: ${e.message}", e)
        }
    }

    private fun createCaptureSessionOnOpenCamera(myGen: Int) {
        val camera = cameraDevice ?: return
        val handler = cameraHandler ?: return

        closeCaptureSessionOnly()

        val targets = mutableListOf<Surface>()
        if (streamingEnabled) {
            encoderSurface?.takeIf { it.isValid }?.let { targets.add(it) }
        }
        localPreviewSurface?.takeIf { it.isValid }?.let { targets.add(it) }

        if (targets.isEmpty()) {
            return
        }

        try {
            val template = if (streamingEnabled) {
                CameraDevice.TEMPLATE_RECORD
            } else {
                CameraDevice.TEMPLATE_PREVIEW
            }
            val builder = camera.createCaptureRequest(template)
            for (t in targets) {
                builder.addTarget(t)
            }
            previewBuilder = builder

            @Suppress("DEPRECATION")
            camera.createCaptureSession(
                targets,
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(session: CameraCaptureSession) {
                        if (myGen != sessionGeneration || cameraDevice !== camera) {
                            session.close()
                            return
                        }
                        captureSession = session
                        updateRepeatingRequestOnCameraThread(currentSettings)
                        if (streamingEnabled) {
                            try {
                                encoder?.setParameters(Bundle().apply {
                                    putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0)
                                })
                            } catch (_: Exception) {
                            }
                        }
                    }

                    override fun onConfigureFailed(session: CameraCaptureSession) {
                        Log.e(TAG, "onConfigureFailed en CameraCaptureSession")
                    }
                },
                handler
            )
        } catch (e: Exception) {
            Log.e(TAG, "Error creando CaptureSession: ${e.message}", e)
        }
    }

    private fun updateRepeatingRequestOnCameraThread(settings: StreamSettings) {
        val session = captureSession ?: return
        val builder = previewBuilder ?: return
        val handler = cameraHandler ?: return

        try {
            val chars = cameraManager.getCameraCharacteristics(settings.cameraId)

            chooseBestFpsRange(chars, settings.fps)?.let { fpsRange ->
                builder.set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, fpsRange)
            }

            val hasFlash = chars.get(CameraCharacteristics.FLASH_INFO_AVAILABLE) ?: false
            if (hasFlash) {
                builder.set(
                    CaptureRequest.FLASH_MODE,
                    if (settings.torch) CaptureRequest.FLASH_MODE_TORCH else CaptureRequest.FLASH_MODE_OFF
                )
            }

            val afModes =
                chars.get(CameraCharacteristics.CONTROL_AF_AVAILABLE_MODES) ?: IntArray(0)
            if (settings.autoFocus && afModes.contains(CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO)) {
                builder.set(
                    CaptureRequest.CONTROL_AF_MODE,
                    CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_VIDEO
                )
            } else if (afModes.contains(CaptureRequest.CONTROL_AF_MODE_AUTO)) {
                builder.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_AUTO)
            }

            val evRange = chars.get(CameraCharacteristics.CONTROL_AE_COMPENSATION_RANGE)
            if (evRange != null) {
                val clampedEv = settings.exposureEv.coerceIn(evRange.lower, evRange.upper)
                builder.set(CaptureRequest.CONTROL_AE_EXPOSURE_COMPENSATION, clampedEv)
            }

            // Balance de blancos (AWB)
            val awbModes =
                chars.get(CameraCharacteristics.CONTROL_AWB_AVAILABLE_MODES) ?: IntArray(0)
            val desiredAwb = when (settings.whiteBalance.lowercase()) {
                "daylight" -> CaptureRequest.CONTROL_AWB_MODE_DAYLIGHT
                "cloudy" -> CaptureRequest.CONTROL_AWB_MODE_CLOUDY_DAYLIGHT
                "incandescent" -> CaptureRequest.CONTROL_AWB_MODE_INCANDESCENT
                "fluorescent" -> CaptureRequest.CONTROL_AWB_MODE_FLUORESCENT
                else -> CaptureRequest.CONTROL_AWB_MODE_AUTO
            }
            if (awbModes.contains(desiredAwb)) {
                builder.set(CaptureRequest.CONTROL_AWB_MODE, desiredAwb)
            } else if (awbModes.contains(CaptureRequest.CONTROL_AWB_MODE_AUTO)) {
                builder.set(CaptureRequest.CONTROL_AWB_MODE, CaptureRequest.CONTROL_AWB_MODE_AUTO)
            }

            // Estabilización de video (OIS + EIS según soporte del sensor)
            val oisModes =
                chars.get(CameraCharacteristics.LENS_INFO_AVAILABLE_OPTICAL_STABILIZATION)
                    ?: IntArray(0)
            if (oisModes.contains(CaptureRequest.LENS_OPTICAL_STABILIZATION_MODE_ON)) {
                builder.set(
                    CaptureRequest.LENS_OPTICAL_STABILIZATION_MODE,
                    if (settings.videoStabilization) {
                        CaptureRequest.LENS_OPTICAL_STABILIZATION_MODE_ON
                    } else {
                        CaptureRequest.LENS_OPTICAL_STABILIZATION_MODE_OFF
                    }
                )
            }
            val eisModes =
                chars.get(CameraCharacteristics.CONTROL_AVAILABLE_VIDEO_STABILIZATION_MODES)
                    ?: IntArray(0)
            if (eisModes.contains(CaptureRequest.CONTROL_VIDEO_STABILIZATION_MODE_ON)) {
                builder.set(
                    CaptureRequest.CONTROL_VIDEO_STABILIZATION_MODE,
                    if (settings.videoStabilization) {
                        CaptureRequest.CONTROL_VIDEO_STABILIZATION_MODE_ON
                    } else {
                        CaptureRequest.CONTROL_VIDEO_STABILIZATION_MODE_OFF
                    }
                )
            }

            val maxZoom =
                (chars.get(CameraCharacteristics.SCALER_AVAILABLE_MAX_DIGITAL_ZOOM) ?: 1.0f)
                    .coerceAtLeast(1.0f)
            val zoomClamped = settings.zoom.coerceIn(1.0f, maxZoom)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                builder.set(CaptureRequest.CONTROL_ZOOM_RATIO, zoomClamped)
            } else {
                val activeRect = chars.get(CameraCharacteristics.SENSOR_INFO_ACTIVE_ARRAY_SIZE)
                if (activeRect != null) {
                    val cropW = (activeRect.width() / zoomClamped).roundToInt().coerceAtLeast(2)
                    val cropH = (activeRect.height() / zoomClamped).roundToInt().coerceAtLeast(2)
                    val left = (activeRect.width() - cropW) / 2
                    val top = (activeRect.height() - cropH) / 2
                    builder.set(
                        CaptureRequest.SCALER_CROP_REGION,
                        Rect(left, top, left + cropW, top + cropH)
                    )
                }
            }

            session.setRepeatingRequest(builder.build(), null, handler)
        } catch (e: Exception) {
            Log.e(TAG, "Error en setRepeatingRequest: ${e.message}", e)
        }
    }

    private fun closeCaptureSessionOnly() {
        try {
            captureSession?.close()
        } catch (_: Exception) {
        }
        captureSession = null
        previewBuilder = null
    }

    private fun closeCameraDeviceOnly() {
        try {
            cameraDevice?.close()
        } catch (_: Exception) {
        }
        cameraDevice = null
        openedCameraId = ""
    }

    private fun stopEncoderOnly() {
        drainFlag?.set(false)
        drainFlag = null

        val worker = drainThread
        drainThread = null
        if (worker != null && worker !== Thread.currentThread()) {
            try {
                worker.join(400)
            } catch (_: InterruptedException) {
            }
        }

        try {
            encoder?.stop()
        } catch (_: Exception) {
        }
        try {
            encoder?.release()
        } catch (_: Exception) {
        }
        encoder = null

        try {
            encoderSurface?.release()
        } catch (_: Exception) {
        }
        encoderSurface = null
    }

    private fun releaseLocalPreviewSurface() {
        try {
            localPreviewSurface?.release()
        } catch (_: Exception) {
        }
        localPreviewSurface = null
    }

    private fun stopAllOnCameraThread() {
        sessionGeneration += 1
        closeCaptureSessionOnly()
        closeCameraDeviceOnly()
        stopEncoderOnly()
        measuredFps = 0f
        measuredBitrateKbps = 0
    }
}
