package com.camcraft

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Matrix
import android.graphics.RectF
import android.graphics.SurfaceTexture
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.hardware.display.DisplayManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.Surface
import android.view.TextureView
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import com.camcraft.i18n.AppLang
import com.camcraft.protocol.CamCraftProtocol
import com.camcraft.protocol.CameraDescriptor
import com.camcraft.protocol.StreamSettings
import com.camcraft.service.CamCraftSession
import com.camcraft.service.StreamingForegroundService
import kotlinx.coroutines.flow.MutableStateFlow
import java.net.Inet4Address
import java.net.NetworkInterface
import java.util.Locale
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sin

class MainActivity : ComponentActivity() {

    companion object {
        const val ACTION_AUTO_START = "com.camcraft.action.AUTO_START"
        const val EXTRA_AUTO_START = "auto_start"
    }

    private val _pendingAutoPermissionPrompt = MutableStateFlow(false)

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        WindowCompat.setDecorFitsSystemWindows(window, false)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            setShowWhenLocked(true)
            setTurnScreenOn(true)
        }

        CamCraftSession.ensureInitialized(applicationContext)
        handleAutoStartIntent(intent)

        setContent {
            val autoPrompt by _pendingAutoPermissionPrompt.collectAsState()
            MaterialTheme(colorScheme = darkColorScheme()) {
                CamCraftFullScreenHud(
                    autoTriggerPermissionRequest = autoPrompt,
                    onAutoTriggerConsumed = { _pendingAutoPermissionPrompt.value = false },
                    onStartService = { startCamCraftService() },
                    onStopService = { stopCamCraftService() },
                    hasCameraPermission = { hasCameraPerm() },
                    hasRequiredPermissions = { checkCamCraftPermissions() }
                )
            }
        }
    }

    override fun onResume() {
        super.onResume()
        if (hasCameraPerm()) {
            CamCraftSession.refreshCameras()
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleAutoStartIntent(intent)
    }

    private fun handleAutoStartIntent(incoming: Intent?) {
        val shouldAutoStart = incoming?.action == ACTION_AUTO_START ||
            incoming?.getBooleanExtra(EXTRA_AUTO_START, false) == true
        if (!shouldAutoStart) return

        if (checkCamCraftPermissions()) {
            startCamCraftService()
        } else {
            _pendingAutoPermissionPrompt.value = true
        }
    }

    private fun hasCameraPerm(): Boolean {
        return ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) ==
            PackageManager.PERMISSION_GRANTED
    }

    private fun checkCamCraftPermissions(): Boolean {
        val micOk = ContextCompat.checkSelfPermission(this, Manifest.permission.RECORD_AUDIO) ==
            PackageManager.PERMISSION_GRANTED
        return hasCameraPerm() && micOk
    }

    private fun startCamCraftService() {
        val intent = Intent(this, StreamingForegroundService::class.java).apply {
            action = StreamingForegroundService.ACTION_START
        }
        startForegroundService(intent)
    }

    private fun stopCamCraftService() {
        val intent = Intent(this, StreamingForegroundService::class.java).apply {
            action = StreamingForegroundService.ACTION_STOP
        }
        startService(intent)
    }
}

private enum class PendingPermissionGoal {
    NONE,
    START_SERVER,
    INITIAL_PREVIEW
}

private val HudGlassBg = Color(0x73000000)       // Negro translúcido (~45%)
private val HudGlassActiveBg = Color(0x991E88E5) // Azul translúcido para estado activo
private val HudBorderColor = Color(0x40FFFFFF)   // Borde sutil blanco (~25%)
private val SidebarGlassBg = Color(0xE0101318)   // Fondo oscuro translúcido del sidebar (~88%)

@Composable
private fun CamCraftFullScreenHud(
    autoTriggerPermissionRequest: Boolean,
    onAutoTriggerConsumed: () -> Unit,
    onStartService: () -> Unit,
    onStopService: () -> Unit,
    hasCameraPermission: () -> Boolean,
    hasRequiredPermissions: () -> Boolean
) {
    val context = LocalContext.current
    val configuration = LocalConfiguration.current
    val isRunning by StreamingForegroundService.isRunning.collectAsState()
    val connectedPeer by StreamingForegroundService.connectedPeer.collectAsState()
    val previewEnabled by CamCraftSession.previewEnabled.collectAsState()
    val gridEnabled by CamCraftSession.gridEnabled.collectAsState()
    val levelEnabled by CamCraftSession.levelEnabled.collectAsState()
    val cameras by CamCraftSession.availableCameras.collectAsState()
    val settings by CamCraftSession.settings.collectAsState()
    val lang by CamCraftSession.language.collectAsState()
    val pairingPin by CamCraftSession.pairingPin.collectAsState()
    val usbOnlyMode by CamCraftSession.usbOnlyMode.collectAsState()

    var sidebarOpen by remember { mutableStateOf(false) }
    val blackScreenMode = settings.blackScreen
    var localIp by remember { mutableStateOf(findLocalIpv4Address(lang)) }
    var permissionDeniedMsg by remember { mutableStateOf<String?>(null) }
    var pendingGoal by remember { mutableStateOf(PendingPermissionGoal.NONE) }
    var cameraPermGranted by remember { mutableStateOf(hasCameraPermission()) }

    val permissionLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.RequestMultiplePermissions()
    ) { result ->
        val camOk = result[Manifest.permission.CAMERA] == true || hasCameraPermission()
        val micOk = result[Manifest.permission.RECORD_AUDIO] == true || hasRequiredPermissions()
        cameraPermGranted = camOk
        CamCraftSession.refreshCameras()

        when (pendingGoal) {
            PendingPermissionGoal.START_SERVER -> {
                if (camOk && micOk) {
                    permissionDeniedMsg = null
                    onStartService()
                } else {
                    permissionDeniedMsg = lang.pick(
                        "Permisos de cámara y micrófono requeridos.",
                        "Camera and microphone permissions are required."
                    )
                }
            }
            else -> {
                if (camOk) {
                    permissionDeniedMsg = null
                    CamCraftSession.setPreviewEnabled(context, true)
                } else {
                    permissionDeniedMsg = lang.pick(
                        "Concede permiso de cámara para ver el visor.",
                        "Grant camera permission to view the preview."
                    )
                }
            }
        }
        pendingGoal = PendingPermissionGoal.NONE
    }

    fun requestPermissions(goal: PendingPermissionGoal) {
        pendingGoal = goal
        val perms = mutableListOf(
            Manifest.permission.CAMERA,
            Manifest.permission.RECORD_AUDIO
        )
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            perms.add(Manifest.permission.POST_NOTIFICATIONS)
        }
        permissionLauncher.launch(perms.toTypedArray())
    }

    LaunchedEffect(Unit) {
        if (!cameraPermGranted) {
            requestPermissions(PendingPermissionGoal.INITIAL_PREVIEW)
        }
    }

    LaunchedEffect(autoTriggerPermissionRequest) {
        if (autoTriggerPermissionRequest) {
            onAutoTriggerConsumed()
            requestPermissions(PendingPermissionGoal.START_SERVER)
        }
    }

    LaunchedEffect(blackScreenMode) {
        if (blackScreenMode) {
            sidebarOpen = false
        }
    }

    DisposableEffect(blackScreenMode) {
        val window = (context as? Activity)?.window
        if (blackScreenMode && window != null) {
            val attrs = window.attributes
            attrs.screenBrightness = 0.01f
            window.attributes = attrs
        }
        onDispose {
            if (window != null) {
                val attrs = window.attributes
                attrs.screenBrightness = WindowManager.LayoutParams.BRIGHTNESS_OVERRIDE_NONE
                window.attributes = attrs
            }
        }
    }

    val activeCamera = cameras.firstOrNull { it.id == settings.cameraId }
    val hasFlash = activeCamera?.hasFlash ?: true
    val maxZoom = (activeCamera?.maxZoom ?: 8.0f).coerceAtLeast(1.0f)

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color.Black)
    ) {
        // ==================== CAPA 0: CÁMARA A PANTALLA COMPLETA ====================
        if (previewEnabled && cameraPermGranted && !blackScreenMode) {
            FullScreenCameraViewfinder(
                settings = settings,
                orientationKey = configuration.orientation,
                onTapFocus = { CamCraftSession.triggerAutofocus() }
            )
            if (gridEnabled) {
                RuleOfThirdsGridOverlay()
            }
            if (levelEnabled) {
                HorizonLevelOverlay(orientationKey = configuration.orientation)
            }
        } else if (!blackScreenMode) {
            Box(
                modifier = Modifier.fillMaxSize(),
                contentAlignment = Alignment.Center
            ) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Text(
                        text = if (!cameraPermGranted) {
                            lang.pick("Permiso de cámara pendiente", "Camera permission pending")
                        } else {
                            lang.pick(
                                "Visor en pausa (ahorro de pantalla)",
                                "Preview paused (screen saver)"
                            )
                        },
                        color = Color.LightGray,
                        style = MaterialTheme.typography.titleMedium
                    )
                    if (!cameraPermGranted) {
                        OutlinedButton(
                            onClick = { requestPermissions(PendingPermissionGoal.INITIAL_PREVIEW) }
                        ) {
                            Text(lang.pick("Conceder permiso", "Grant permission"))
                        }
                    }
                }
            }
        }

        // ==================== CAPA 1: HUD FLOTANTE EN LOS MARCOS ====================
        Box(
            modifier = Modifier
                .fillMaxSize()
                .systemBarsPadding()
                .padding(12.dp)
        ) {
            // --- MARCO SUPERIOR: Estado/IP (Izquierda) + Iniciar y Sidebar (Derecha) ---
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .align(Alignment.TopCenter),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Surface(
                    color = HudGlassBg,
                    shape = RoundedCornerShape(20.dp),
                    border = BorderStroke(1.dp, HudBorderColor)
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        val dotColor = when {
                            !isRunning -> Color.Gray
                            connectedPeer != null -> Color(0xFF00E676)
                            else -> Color(0xFFFFD54F)
                        }
                        Box(
                            modifier = Modifier
                                .size(9.dp)
                                .background(dotColor, CircleShape)
                        )
                        val netLabel = if (usbOnlyMode) {
                            lang.pick("Solo USB", "USB only")
                        } else {
                            "$localIp:${CamCraftProtocol.DEFAULT_PORT}"
                        }
                        val label = when {
                            !isRunning -> "${lang.pick("Detenido", "Stopped")} • PIN $pairingPin"
                            connectedPeer != null -> "AES-256 • PC ($connectedPeer)"
                            else -> "$netLabel • PIN $pairingPin"
                        }
                        Text(
                            text = label,
                            color = Color.White,
                            fontFamily = FontFamily.Monospace,
                            style = MaterialTheme.typography.labelMedium
                        )
                    }
                }

                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    HudFrameButton(
                        text = if (isRunning) {
                            lang.pick("Detener", "Stop")
                        } else {
                            lang.pick("Iniciar", "Start")
                        },
                        active = isRunning,
                        activeColor = Color(0xAA2E7D32),
                        onClick = {
                            localIp = findLocalIpv4Address(lang)
                            if (!isRunning) {
                                if (hasRequiredPermissions()) {
                                    onStartService()
                                } else {
                                    requestPermissions(PendingPermissionGoal.START_SERVER)
                                }
                            } else {
                                onStopService()
                            }
                        }
                    )

                    HudFrameButton(
                        text = if (sidebarOpen) "✕" else "☰",
                        active = sidebarOpen,
                        onClick = { sidebarOpen = !sidebarOpen }
                    )
                }
            }

            // --- MARCO LATERAL IZQUIERDO: Visor, Micrófono y Modo AF ---
            Column(
                modifier = Modifier.align(Alignment.CenterStart),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                HudFrameButton(
                    text = if (previewEnabled) {
                        lang.pick("Visor ON", "Preview ON")
                    } else {
                        lang.pick("Visor OFF", "Preview OFF")
                    },
                    active = previewEnabled,
                    onClick = {
                        if (!previewEnabled && !hasCameraPermission()) {
                            requestPermissions(PendingPermissionGoal.INITIAL_PREVIEW)
                        } else {
                            CamCraftSession.setPreviewEnabled(context, !previewEnabled)
                        }
                    }
                )

                HudFrameButton(
                    text = if (settings.audioEnabled) "Mic ON" else "Mic OFF",
                    active = settings.audioEnabled,
                    onClick = {
                        CamCraftSession.updateSettingsFromPhone(
                            context,
                            settings.copy(audioEnabled = !settings.audioEnabled)
                        )
                    }
                )

                HudFrameButton(
                    text = if (settings.autoFocus) {
                        lang.pick("AF Auto", "AF Auto")
                    } else {
                        lang.pick("AF Fijo", "AF Fixed")
                    },
                    active = settings.autoFocus,
                    onClick = {
                        CamCraftSession.updateSettingsFromPhone(
                            context,
                            settings.copy(autoFocus = !settings.autoFocus)
                        )
                    }
                )

                HudFrameButton(
                    text = lang.pick("Guía 3×3", "3×3 Grid"),
                    active = gridEnabled,
                    onClick = {
                        CamCraftSession.setGridEnabled(context, !gridEnabled)
                    }
                )

                HudFrameButton(
                    text = lang.pick("Nivel", "Level"),
                    active = levelEnabled,
                    onClick = {
                        CamCraftSession.setLevelEnabled(context, !levelEnabled)
                    }
                )

                HudFrameButton(
                    text = lang.pick("Pantalla negra", "Black screen"),
                    active = blackScreenMode,
                    onClick = {
                        sidebarOpen = false
                        CamCraftSession.updateSettingsFromPhone(
                            context,
                            settings.copy(blackScreen = true)
                        )
                    }
                )
            }

            permissionDeniedMsg?.let { msg ->
                Surface(
                    color = Color(0xCC8E0000),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .padding(top = 48.dp)
                ) {
                    Text(
                        text = msg,
                        color = Color.White,
                        style = MaterialTheme.typography.bodySmall,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp)
                    )
                }
            }

            // --- MARCO INFERIOR: Presets rápidos de Zoom + Linterna, Enfocar y Cambiar Lente ---
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .align(Alignment.BottomCenter),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                if (maxZoom > 1.05f) {
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        val presets = buildList {
                            add(1.0f)
                            if (maxZoom >= 2.0f) add(2.0f)
                            if (maxZoom >= 4.0f) add(4.0f)
                        }
                        for (zp in presets) {
                            val isSelected = abs(settings.zoom - zp) < 0.15f
                            HudFrameButton(
                                text = String.format(Locale.US, "%.0fx", zp),
                                active = isSelected,
                                onClick = {
                                    CamCraftSession.updateSettingsFromPhone(
                                        context,
                                        settings.copy(zoom = zp)
                                    )
                                }
                            )
                        }
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    HudFrameButton(
                        text = if (settings.torch && hasFlash) {
                            lang.pick("Linterna ON", "Torch ON")
                        } else {
                            lang.pick("Linterna", "Torch")
                        },
                        active = settings.torch && hasFlash,
                        enabled = hasFlash,
                        onClick = {
                            CamCraftSession.updateSettingsFromPhone(
                                context,
                                settings.copy(torch = !settings.torch)
                            )
                        }
                    )

                    HudFrameButton(
                        text = "${lang.pick("Enfocar", "Focus")} • ${settings.width}x${settings.height}",
                        active = false,
                        onClick = { CamCraftSession.triggerAutofocus() }
                    )

                    HudFrameButton(
                        text = if (activeCamera?.facing == "front") {
                            lang.pick("Frontal ↻", "Front ↻")
                        } else {
                            lang.pick("Trasera ↻", "Rear ↻")
                        },
                        active = false,
                        enabled = cameras.size >= 2,
                        onClick = { CamCraftSession.switchNextCameraFromPhone(context) }
                    )
                }
            }
        }

        // ==================== CAPA 2: SIDEBAR DESLIZABLE DE AJUSTES COMPLEJOS ====================
        AnimatedVisibility(
            visible = sidebarOpen,
            enter = fadeIn(),
            exit = fadeOut()
        ) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color(0x44000000))
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null
                    ) { sidebarOpen = false }
            )
        }

        AnimatedVisibility(
            visible = sidebarOpen,
            modifier = Modifier.align(Alignment.CenterEnd),
            enter = slideInHorizontally(initialOffsetX = { it }),
            exit = slideOutHorizontally(targetOffsetX = { it })
        ) {
            AdvancedSettingsSidebar(
                lang = lang,
                cameras = cameras,
                settings = settings,
                localIp = localIp,
                pairingPin = pairingPin,
                usbOnlyMode = usbOnlyMode,
                onChangeLanguage = { newLang ->
                    CamCraftSession.setLanguage(context, newLang)
                    localIp = findLocalIpv4Address(newLang)
                },
                onRegeneratePin = { CamCraftSession.regeneratePin(context) },
                onToggleUsbOnly = { CamCraftSession.setUsbOnlyMode(context, it) },
                onRefreshIp = { localIp = findLocalIpv4Address(lang) },
                onClose = { sidebarOpen = false },
                onUpdate = { updated ->
                    CamCraftSession.updateSettingsFromPhone(context, updated)
                }
            )
        }

        // ==================== CAPA 3: PANTALLA NEGRA (AHORRO OLED) ====================
        if (blackScreenMode) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color.Black)
                    .pointerInput(settings) {
                        detectTapGestures(
                            onDoubleTap = {
                                CamCraftSession.updateSettingsFromPhone(
                                    context,
                                    settings.copy(blackScreen = false)
                                )
                            }
                        )
                    },
                contentAlignment = Alignment.BottomCenter
            ) {
                Text(
                    text = lang.pick("Doble toque para salir", "Double tap to exit"),
                    color = Color(0x38FFFFFF),
                    style = MaterialTheme.typography.labelMedium,
                    modifier = Modifier
                        .systemBarsPadding()
                        .padding(bottom = 24.dp)
                )
            }
        }
    }
}

@Composable
private fun RuleOfThirdsGridOverlay() {
    Canvas(modifier = Modifier.fillMaxSize()) {
        val w = size.width
        val h = size.height
        val x1 = w / 3f
        val x2 = 2f * w / 3f
        val y1 = h / 3f
        val y2 = 2f * h / 3f

        val shadowColor = Color(0x40000000)
        val lineColor = Color(0x80FFFFFF)
        val shadowStroke = 2.dp.toPx()
        val lineStroke = 1.dp.toPx()

        val lines = listOf(
            Offset(x1, 0f) to Offset(x1, h),
            Offset(x2, 0f) to Offset(x2, h),
            Offset(0f, y1) to Offset(w, y1),
            Offset(0f, y2) to Offset(w, y2),
        )

        for ((start, end) in lines) {
            drawLine(color = shadowColor, start = start, end = end, strokeWidth = shadowStroke)
            drawLine(color = lineColor, start = start, end = end, strokeWidth = lineStroke)
        }
    }
}

@Composable
private fun HorizonLevelOverlay(orientationKey: Int) {
    val context = LocalContext.current
    var tiltDeg by remember { mutableFloatStateOf(0f) }

    DisposableEffect(context, orientationKey) {
        val sensorManager = context.getSystemService(Context.SENSOR_SERVICE) as? SensorManager
        val accel = sensorManager?.getDefaultSensor(Sensor.TYPE_ACCELEROMETER)
        val displayManager = context.getSystemService(Context.DISPLAY_SERVICE) as? DisplayManager

        var smoothed = 0f
        var initialized = false

        val listener = object : SensorEventListener {
            override fun onSensorChanged(event: SensorEvent) {
                val ax = event.values[0]
                val ay = event.values[1]
                val rotation = displayManager?.getDisplay(android.view.Display.DEFAULT_DISPLAY)?.rotation
                    ?: Surface.ROTATION_0

                val (gx, gy) = when (rotation) {
                    Surface.ROTATION_90 -> -ay to ax
                    Surface.ROTATION_180 -> -ax to -ay
                    Surface.ROTATION_270 -> ay to -ax
                    else -> ax to ay
                }

                val rawDeg = Math.toDegrees(atan2(gx.toDouble(), gy.toDouble())).toFloat()
                if (!initialized) {
                    smoothed = rawDeg
                    initialized = true
                } else {
                    var delta = rawDeg - smoothed
                    if (delta > 180f) delta -= 360f
                    if (delta < -180f) delta += 360f
                    smoothed += delta * 0.18f
                }
                tiltDeg = smoothed
            }

            override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) = Unit
        }

        if (accel != null) {
            sensorManager.registerListener(listener, accel, SensorManager.SENSOR_DELAY_UI)
        }
        onDispose {
            sensorManager?.unregisterListener(listener)
        }
    }

    val isLevel = abs(tiltDeg) <= 1.5f
    val activeColor = if (isLevel) Color(0xFF00E676) else Color(0xD9FFFFFF)
    val refColor = Color(0x70FFFFFF)

    Box(modifier = Modifier.fillMaxSize()) {
        Canvas(modifier = Modifier.fillMaxSize()) {
            val cx = size.width / 2f
            val cy = size.height / 2f
            val halfSpan = min(size.width, size.height) * 0.22f
            val refGap = halfSpan + 14.dp.toPx()
            val refLen = 18.dp.toPx()
            val shadowStroke = 3.dp.toPx()
            val mainStroke = 2.dp.toPx()

            // Marcas de referencia horizontales fijas a izquierda y derecha
            val leftRefStart = Offset(cx - refGap - refLen, cy)
            val leftRefEnd = Offset(cx - refGap, cy)
            val rightRefStart = Offset(cx + refGap, cy)
            val rightRefEnd = Offset(cx + refGap + refLen, cy)

            drawLine(Color(0x55000000), leftRefStart, leftRefEnd, shadowStroke)
            drawLine(refColor, leftRefStart, leftRefEnd, mainStroke)
            drawLine(Color(0x55000000), rightRefStart, rightRefEnd, shadowStroke)
            drawLine(refColor, rightRefStart, rightRefEnd, mainStroke)

            // Barra dinámica de horizonte
            val rad = Math.toRadians(tiltDeg.toDouble())
            val dx = (cos(rad) * halfSpan).toFloat()
            val dy = (sin(rad) * halfSpan).toFloat()
            val start = Offset(cx - dx, cy - dy)
            val end = Offset(cx + dx, cy + dy)

            drawLine(Color(0x66000000), start, end, shadowStroke + 1.dp.toPx())
            drawLine(activeColor, start, end, mainStroke + 0.5.dp.toPx())
        }

        Surface(
            color = Color(0x66000000),
            shape = RoundedCornerShape(10.dp),
            modifier = Modifier
                .align(Alignment.Center)
                .offset(y = 26.dp)
        ) {
            Text(
                text = String.format(Locale.US, "%+.1f°", tiltDeg),
                color = activeColor,
                fontFamily = FontFamily.Monospace,
                style = MaterialTheme.typography.labelSmall,
                modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp)
            )
        }
    }
}

@Composable
private fun HudFrameButton(
    text: String,
    active: Boolean,
    enabled: Boolean = true,
    activeColor: Color = HudGlassActiveBg,
    onClick: () -> Unit
) {
    val bg = when {
        !enabled -> Color(0x40000000)
        active -> activeColor
        else -> HudGlassBg
    }
    val textColor = if (enabled) Color.White else Color(0x77FFFFFF)

    Surface(
        color = bg,
        shape = RoundedCornerShape(18.dp),
        border = BorderStroke(1.dp, HudBorderColor),
        modifier = Modifier.clickable(enabled = enabled, onClick = onClick)
    ) {
        Text(
            text = text,
            color = textColor,
            style = MaterialTheme.typography.labelLarge,
            fontWeight = if (active) FontWeight.Bold else FontWeight.Medium,
            modifier = Modifier.padding(horizontal = 13.dp, vertical = 8.dp)
        )
    }
}

@Composable
private fun FullScreenCameraViewfinder(
    settings: StreamSettings,
    orientationKey: Int,
    onTapFocus: () -> Unit
) {
    val context = LocalContext.current
    var textureViewRef by remember { mutableStateOf<TextureView?>(null) }

    LaunchedEffect(settings.width, settings.height, settings.cameraId, orientationKey) {
        textureViewRef?.let { tv ->
            if (tv.width > 0 && tv.height > 0) {
                applyFullScreenTransform(tv, tv.width, tv.height, settings.width, settings.height)
            }
        }
    }

    DisposableEffect(context, settings.width, settings.height) {
        val dm = context.getSystemService(Context.DISPLAY_SERVICE) as DisplayManager
        val listener = object : DisplayManager.DisplayListener {
            override fun onDisplayAdded(displayId: Int) = Unit
            override fun onDisplayRemoved(displayId: Int) = Unit
            override fun onDisplayChanged(displayId: Int) {
                textureViewRef?.let { tv ->
                    if (tv.width > 0 && tv.height > 0) {
                        applyFullScreenTransform(
                            tv,
                            tv.width,
                            tv.height,
                            settings.width,
                            settings.height
                        )
                    }
                }
            }
        }
        dm.registerDisplayListener(listener, Handler(Looper.getMainLooper()))
        onDispose {
            dm.unregisterDisplayListener(listener)
            CamCraftSession.attachPreviewSurfaceTexture(context, null)
        }
    }

    AndroidView(
        modifier = Modifier
            .fillMaxSize()
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null
            ) { onTapFocus() },
        factory = { ctx ->
            TextureView(ctx).apply {
                textureViewRef = this
                surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                    override fun onSurfaceTextureAvailable(
                        surface: SurfaceTexture,
                        width: Int,
                        height: Int
                    ) {
                        applyFullScreenTransform(
                            this@apply,
                            width,
                            height,
                            settings.width,
                            settings.height
                        )
                        CamCraftSession.attachPreviewSurfaceTexture(ctx, surface)
                    }

                    override fun onSurfaceTextureSizeChanged(
                        surface: SurfaceTexture,
                        width: Int,
                        height: Int
                    ) {
                        applyFullScreenTransform(
                            this@apply,
                            width,
                            height,
                            settings.width,
                            settings.height
                        )
                    }

                    override fun onSurfaceTextureDestroyed(surface: SurfaceTexture): Boolean {
                        CamCraftSession.attachPreviewSurfaceTexture(ctx, null)
                        return true
                    }

                    override fun onSurfaceTextureUpdated(surface: SurfaceTexture) = Unit
                }
                surfaceTexture?.let { existing ->
                    if (width > 0 && height > 0) {
                        applyFullScreenTransform(this, width, height, settings.width, settings.height)
                    }
                    CamCraftSession.attachPreviewSurfaceTexture(ctx, existing)
                }
            }
        },
        update = { tv ->
            textureViewRef = tv
            if (tv.width > 0 && tv.height > 0) {
                applyFullScreenTransform(tv, tv.width, tv.height, settings.width, settings.height)
            }
        }
    )
}

private fun applyFullScreenTransform(
    textureView: TextureView,
    viewWidth: Int,
    viewHeight: Int,
    streamWidth: Int,
    streamHeight: Int
) {
    if (viewWidth <= 0 || viewHeight <= 0) return

    val rotation = textureView.display?.rotation ?: Surface.ROTATION_0

    val bufferShort = min(streamWidth, streamHeight).coerceAtLeast(1).toFloat()
    val bufferLong = max(streamWidth, streamHeight).coerceAtLeast(1).toFloat()
    val vw = viewWidth.toFloat()
    val vh = viewHeight.toFloat()
    val centerX = vw / 2f
    val centerY = vh / 2f

    val matrix = Matrix()
    if (rotation == Surface.ROTATION_90 || rotation == Surface.ROTATION_270) {
        val viewRect = RectF(0f, 0f, vw, vh)
        val bufferRect = RectF(0f, 0f, bufferShort, bufferLong)
        bufferRect.offset(centerX - bufferRect.centerX(), centerY - bufferRect.centerY())
        matrix.setRectToRect(viewRect, bufferRect, Matrix.ScaleToFit.FILL)

        val scale = max(vh / bufferShort, vw / bufferLong)
        matrix.postScale(scale, scale, centerX, centerY)
        matrix.postRotate((90 * (rotation - 2)).toFloat(), centerX, centerY)
    } else {
        val curScaleX = vw / bufferShort
        val curScaleY = vh / bufferLong
        val targetScale = max(curScaleX, curScaleY)
        matrix.setScale(targetScale / curScaleX, targetScale / curScaleY, centerX, centerY)
        if (rotation == Surface.ROTATION_180) {
            matrix.postRotate(180f, centerX, centerY)
        }
    }

    textureView.setTransform(matrix)
}

@Composable
private fun AdvancedSettingsSidebar(
    lang: AppLang,
    cameras: List<CameraDescriptor>,
    settings: StreamSettings,
    localIp: String,
    pairingPin: String,
    usbOnlyMode: Boolean,
    onChangeLanguage: (AppLang) -> Unit,
    onRegeneratePin: () -> Unit,
    onToggleUsbOnly: (Boolean) -> Unit,
    onRefreshIp: () -> Unit,
    onClose: () -> Unit,
    onUpdate: (StreamSettings) -> Unit
) {
    val activeCamera = cameras.firstOrNull { it.id == settings.cameraId }
    val maxZoom = (activeCamera?.maxZoom ?: 8.0f).coerceAtLeast(1.0f)

    Surface(
        color = SidebarGlassBg,
        border = BorderStroke(1.dp, HudBorderColor),
        modifier = Modifier
            .fillMaxHeight()
            .width(310.dp)
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null
            ) { /* consumir toques dentro del sidebar */ }
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .systemBarsPadding()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = lang.pick("Ajustes Avanzados", "Advanced Settings"),
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                    color = Color.White
                )
                TextButton(onClick = onClose) {
                    Text(lang.pick("Ocultar ✕", "Hide ✕"))
                }
            }

            HorizontalDivider(color = HudBorderColor)

            // 0. Idioma / Language
            Text(
                text = lang.pick("Idioma / Language:", "Language / Idioma:"),
                style = MaterialTheme.typography.labelLarge,
                color = Color.LightGray
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                for (option in AppLang.entries) {
                    FilterChip(
                        selected = lang == option,
                        onClick = { onChangeLanguage(option) },
                        label = { Text(option.nativeName) }
                    )
                }
            }

            HorizontalDivider(color = HudBorderColor)

            // 1. Selector completo de lentes
            Text(
                text = lang.pick("Cámara / Lente:", "Camera / Lens:"),
                style = MaterialTheme.typography.labelLarge,
                color = Color.LightGray
            )
            val lensList = cameras.ifEmpty {
                listOf(
                    CameraDescriptor("0", lang.pick("Trasera (0)", "Rear (0)"), "back", 8f, true, emptyList()),
                    CameraDescriptor("1", lang.pick("Frontal (1)", "Front (1)"), "front", 4f, false, emptyList())
                )
            }
            Row(
                modifier = Modifier.horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                for (cam in lensList) {
                    FilterChip(
                        selected = settings.cameraId == cam.id,
                        onClick = { onUpdate(settings.copy(cameraId = cam.id)) },
                        label = { Text(cam.name) }
                    )
                }
            }

            // 2. Resolución
            Text(
                text = lang.pick("Resolución:", "Resolution:"),
                style = MaterialTheme.typography.labelLarge,
                color = Color.LightGray
            )
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for ((w, h, label) in listOf(
                    Triple(1920, 1080, "1080p"),
                    Triple(1280, 720, "720p"),
                    Triple(640, 480, "480p")
                )) {
                    FilterChip(
                        selected = settings.width == w && settings.height == h,
                        onClick = { onUpdate(settings.copy(width = w, height = h)) },
                        label = { Text(label) }
                    )
                }
            }

            // 3. FPS
            Text(
                text = lang.pick("Cuadros por segundo (FPS):", "Frames per second (FPS):"),
                style = MaterialTheme.typography.labelLarge,
                color = Color.LightGray
            )
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for (fps in listOf(24, 30, 60)) {
                    FilterChip(
                        selected = settings.fps == fps,
                        onClick = { onUpdate(settings.copy(fps = fps)) },
                        label = { Text("$fps") }
                    )
                }
            }

            // 4. Bitrate
            Text(
                text = "Bitrate: ${settings.bitrateKbps} kbps",
                style = MaterialTheme.typography.labelLarge,
                color = Color.LightGray
            )
            Slider(
                value = settings.bitrateKbps.toFloat().coerceIn(1000f, 16000f),
                onValueChange = { kbps ->
                    val stepped = ((kbps / 500f).roundToInt() * 500).coerceIn(1000, 16000)
                    if (stepped != settings.bitrateKbps) {
                        onUpdate(settings.copy(bitrateKbps = stepped))
                    }
                },
                valueRange = 1000f..16000f
            )

            HorizontalDivider(color = HudBorderColor)

            // 5. Zoom fino
            if (maxZoom > 1.0f) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        text = String.format(
                            Locale.US,
                            "${lang.pick("Zoom fino", "Fine zoom")}: %.2fx",
                            settings.zoom
                        ),
                        style = MaterialTheme.typography.labelLarge,
                        color = Color.LightGray
                    )
                    if (settings.zoom > 1.05f) {
                        TextButton(onClick = { onUpdate(settings.copy(zoom = 1.0f)) }) {
                            Text("1.0x")
                        }
                    }
                }
                Slider(
                    value = settings.zoom.coerceIn(1.0f, maxZoom),
                    onValueChange = { z -> onUpdate(settings.copy(zoom = z)) },
                    valueRange = 1.0f..maxZoom
                )
            }

            // 6. Exposición EV
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = "${lang.pick("Exposición", "Exposure")} (EV): ${settings.exposureEv}",
                    style = MaterialTheme.typography.labelLarge,
                    color = Color.LightGray
                )
                if (settings.exposureEv != 0) {
                    TextButton(onClick = { onUpdate(settings.copy(exposureEv = 0)) }) {
                        Text("0 EV")
                    }
                }
            }
            Slider(
                value = settings.exposureEv.toFloat().coerceIn(-4f, 4f),
                onValueChange = { ev -> onUpdate(settings.copy(exposureEv = ev.roundToInt())) },
                valueRange = -4f..4f,
                steps = 7
            )

            // 6b. Balance de blancos
            Text(
                text = lang.pick("Balance de blancos:", "White balance:"),
                style = MaterialTheme.typography.labelLarge,
                color = Color.LightGray
            )
            val wbOptions = listOf(
                "auto" to "Auto",
                "daylight" to lang.pick("Luz día", "Daylight"),
                "cloudy" to lang.pick("Nublado", "Cloudy"),
                "incandescent" to lang.pick("Tungsteno", "Incandescent"),
                "fluorescent" to lang.pick("Fluorescente", "Fluorescent")
            )
            Row(
                modifier = Modifier.horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                for ((value, label) in wbOptions) {
                    FilterChip(
                        selected = settings.whiteBalance == value,
                        onClick = { onUpdate(settings.copy(whiteBalance = value)) },
                        label = { Text(label) }
                    )
                }
            }

            SidebarSwitchRow(
                title = lang.pick("Estabilización de video", "Video stabilization"),
                checked = settings.videoStabilization,
                onCheckedChange = { onUpdate(settings.copy(videoStabilization = it)) }
            )

            HorizontalDivider(color = HudBorderColor)

            // 7. Salida en PC (Rotación y Espejo)
            Text(
                text = lang.pick("Rotación enviada a PC:", "Rotation sent to PC:"),
                style = MaterialTheme.typography.labelLarge,
                color = Color.LightGray
            )
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                for (deg in listOf(0, 90, 180, 270)) {
                    FilterChip(
                        selected = settings.rotationDeg == deg,
                        onClick = { onUpdate(settings.copy(rotationDeg = deg)) },
                        label = { Text("$deg°") }
                    )
                }
            }

            SidebarSwitchRow(
                title = lang.pick("Espejo Horizontal (PC)", "Horizontal Mirror (PC)"),
                checked = settings.mirrorHorizontal,
                onCheckedChange = { onUpdate(settings.copy(mirrorHorizontal = it)) }
            )
            SidebarSwitchRow(
                title = lang.pick("Espejo Vertical (PC)", "Vertical Mirror (PC)"),
                checked = settings.mirrorVertical,
                onCheckedChange = { onUpdate(settings.copy(mirrorVertical = it)) }
            )

            HorizontalDivider(color = HudBorderColor)

            // 8. Seguridad y Red
            Text(
                text = lang.pick("Seguridad (ECDH + AES-256-GCM)", "Security (ECDH + AES-256-GCM)"),
                style = MaterialTheme.typography.labelLarge,
                color = Color(0xFF69F0AE)
            )
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column {
                    Text(
                        text = lang.pick("PIN de conexión:", "Connection PIN:"),
                        style = MaterialTheme.typography.labelMedium,
                        color = Color.Gray
                    )
                    Text(
                        text = pairingPin,
                        style = MaterialTheme.typography.titleLarge,
                        fontFamily = FontFamily.Monospace,
                        fontWeight = FontWeight.Bold,
                        color = Color.White
                    )
                }
                OutlinedButton(onClick = onRegeneratePin) {
                    Text(lang.pick("Nuevo PIN", "New PIN"))
                }
            }

            SidebarSwitchRow(
                title = lang.pick("Solo USB (bloquear Wi-Fi)", "USB only (block Wi-Fi)"),
                checked = usbOnlyMode,
                onCheckedChange = onToggleUsbOnly
            )

            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column {
                    Text(
                        text = lang.pick("Red Wi-Fi:", "Wi-Fi Network:"),
                        style = MaterialTheme.typography.labelMedium,
                        color = Color.Gray
                    )
                    Text(
                        text = if (usbOnlyMode) {
                            lang.pick("Deshabilitado (Solo USB)", "Disabled (USB only)")
                        } else {
                            "$localIp:${CamCraftProtocol.DEFAULT_PORT}"
                        },
                        fontFamily = FontFamily.Monospace,
                        color = if (usbOnlyMode) Color.Gray else Color.White
                    )
                }
                if (!usbOnlyMode) {
                    TextButton(onClick = onRefreshIp) {
                        Text(lang.pick("Actualizar", "Refresh"))
                    }
                }
            }

            HorizontalDivider(color = HudBorderColor)

            // 9. Acerca de
            Text(
                text = lang.pick("Acerca de", "About"),
                style = MaterialTheme.typography.labelLarge,
                color = Color.LightGray
            )
            Text(
                text = "CamCraft v${appVersionName(LocalContext.current)}",
                color = Color.White,
                fontWeight = FontWeight.SemiBold
            )
            Text(
                text = "${lang.pick("Versión de compilación", "Build version")}: ${appVersionCode(LocalContext.current)}",
                style = MaterialTheme.typography.bodySmall,
                color = Color.Gray
            )
        }
    }
}

@Composable
private fun SidebarSwitchRow(
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(text = title, color = Color.White, modifier = Modifier.weight(1f))
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}

@Suppress("DEPRECATION")
private fun packageInfoOf(context: Context) =
    runCatching { context.packageManager.getPackageInfo(context.packageName, 0) }.getOrNull()

private fun appVersionName(context: Context): String =
    packageInfoOf(context)?.versionName ?: "?"

@Suppress("DEPRECATION")
private fun appVersionCode(context: Context): Long {
    val info = packageInfoOf(context) ?: return 0L
    return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
        info.longVersionCode
    } else {
        info.versionCode.toLong()
    }
}

private fun findLocalIpv4Address(lang: AppLang): String {
    val none = lang.pick("Sin red Wi-Fi", "No Wi-Fi")
    return try {
        val interfaces = NetworkInterface.getNetworkInterfaces() ?: return none
        for (iface in interfaces) {
            if (!iface.isUp || iface.isLoopback) continue
            for (addr in iface.inetAddresses) {
                if (addr is Inet4Address && !addr.isLoopbackAddress) {
                    return addr.hostAddress ?: continue
                }
            }
        }
        none
    } catch (_: Exception) {
        none
    }
}
