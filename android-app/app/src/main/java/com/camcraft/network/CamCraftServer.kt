package com.camcraft.network

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.os.Build
import com.camcraft.capture.AudioStreamer
import com.camcraft.capture.CameraController
import com.camcraft.protocol.CamCraftCrypto
import com.camcraft.protocol.CamCraftProtocol
import com.camcraft.protocol.ControlJsonBuilder
import com.camcraft.protocol.StreamSettings
import org.json.JSONObject
import java.io.BufferedOutputStream
import java.io.DataInputStream
import java.io.OutputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicReference

class CamCraftServer(
    private val context: Context,
    private val cameraController: CameraController,
    private val port: Int = CamCraftProtocol.DEFAULT_PORT,
    private val usbOnly: Boolean = false,
    private val pinProvider: () -> String,
    private val onClientStateChanged: (connectedAddress: String?) -> Unit,
    private val onSettingsReceivedFromPc: (settings: StreamSettings, isInitialHandshake: Boolean) -> StreamSettings
) {
    @Volatile
    private var serverRunning = false
    private var serverSocket: ServerSocket? = null
    private var activeClient: Socket? = null
    private var activeOutput: OutputStream? = null
    private var activeTxCipher: CamCraftCrypto.CipherChannel? = null
    private val writeLock = Any()
    private val controlTxExecutor = Executors.newSingleThreadExecutor()
    private val pendingSettingsToSync = AtomicReference<StreamSettings?>(null)
    private val mdnsAdvertiser = MdnsAdvertiser(context)

    private val audioStreamer = AudioStreamer { pcmBytes, ptsUs ->
        sendPacketSafe(
            CamCraftProtocol.Packet(
                type = CamCraftProtocol.TYPE_AUDIO_FRAME,
                flags = 0, // PCM s16le 48 kHz mono
                timestampUs = ptsUs,
                payload = pcmBytes
            )
        )
    }

    fun start(): Boolean {
        if (serverRunning) return true
        val srv = try {
            val bindAddr = if (usbOnly) {
                InetAddress.getByName("127.0.0.1")
            } else {
                InetAddress.getByName("0.0.0.0")
            }
            ServerSocket(port, 4, bindAddr).apply { reuseAddress = true }
        } catch (_: Exception) {
            return false
        }
        serverSocket = srv
        serverRunning = true
        if (!usbOnly) {
            mdnsAdvertiser.start(port)
        }
        Thread({ acceptLoop(srv) }, "CamCraftServerAccept").start()
        return true
    }

    fun stop() {
        serverRunning = false
        mdnsAdvertiser.stop()
        closeActiveClient()
        try {
            serverSocket?.close()
        } catch (_: Exception) {
        }
        serverSocket = null
        controlTxExecutor.shutdown()
        cameraController.setStreamingEnabled(false)
        audioStreamer.stop()
    }

    fun setAudioEnabled(enabled: Boolean) {
        audioStreamer.enabled = enabled
    }

    fun sendEncodedVideoPacket(payload: ByteArray, flags: Int, ptsUs: Long) {
        sendPacketSafe(
            CamCraftProtocol.Packet(
                type = CamCraftProtocol.TYPE_VIDEO_H264,
                flags = flags,
                timestampUs = ptsUs,
                payload = payload
            )
        )
    }

    fun sendSettingsToPc(settings: StreamSettings) {
        val outExists = synchronized(writeLock) { activeOutput != null }
        if (!outExists) return
        val wasNull = pendingSettingsToSync.getAndSet(settings) == null
        if (wasNull) {
            controlTxExecutor.execute {
                val latest = pendingSettingsToSync.getAndSet(null) ?: return@execute
                sendPacketSafe(
                    CamCraftProtocol.Packet(
                        type = CamCraftProtocol.TYPE_CONTROL_JSON,
                        flags = 0,
                        timestampUs = System.nanoTime() / 1_000L,
                        payload = latest.toApplySettingsJson()
                    )
                )
            }
        }
    }

    private fun acceptLoop(srv: ServerSocket) {
        try {
            while (serverRunning) {
                val socket = srv.accept()
                socket.tcpNoDelay = true
                closeActiveClient()
                handleClient(socket)
            }
        } catch (_: Exception) {
        }
    }

    private fun handleClient(socket: Socket) {
        activeClient = socket
        val out = BufferedOutputStream(socket.getOutputStream(), 64 * 1024)
        val input = DataInputStream(socket.getInputStream())

        // 0. Handshake criptográfico obligatorio (ECDH P-256 + PIN de 6 dígitos -> AES-256-GCM)
        val hsResult = try {
            socket.soTimeout = 5000
            val handshake = CamCraftCrypto.ServerHandshake()
            CamCraftProtocol.writePacket(
                out,
                CamCraftProtocol.Packet(
                    type = CamCraftProtocol.TYPE_AUTH_SERVER_HELLO,
                    flags = 0,
                    timestampUs = System.nanoTime() / 1_000L,
                    payload = handshake.serverHelloPayload
                )
            )

            val clientPkt = CamCraftProtocol.readPacket(input)
            if (clientPkt.type != CamCraftProtocol.TYPE_AUTH_CLIENT_HELLO) {
                null
            } else {
                handshake.verifyClientHello(clientPkt.payload, pinProvider())
            }
        } catch (_: Exception) {
            null
        }

        if (hsResult == null) {
            try {
                CamCraftProtocol.writePacket(
                    out,
                    CamCraftProtocol.Packet(
                        type = CamCraftProtocol.TYPE_AUTH_RESULT,
                        flags = 0,
                        timestampUs = System.nanoTime() / 1_000L,
                        payload = byteArrayOf(0)
                    )
                )
            } catch (_: Exception) {
            }
            closeActiveClient()
            return
        }

        try {
            socket.soTimeout = 0
            CamCraftProtocol.writePacket(
                out,
                CamCraftProtocol.Packet(
                    type = CamCraftProtocol.TYPE_AUTH_RESULT,
                    flags = 0,
                    timestampUs = System.nanoTime() / 1_000L,
                    payload = hsResult.authResultPayload
                )
            )
        } catch (_: Exception) {
            closeActiveClient()
            return
        }

        synchronized(writeLock) {
            activeOutput = out
            activeTxCipher = hsResult.txCipherS2C
        }
        val rxCipher = hsResult.rxCipherC2S

        val remoteLabel = socket.inetAddress?.hostAddress ?: "PC"
        onClientStateChanged(remoteLabel)

        // 1. Enviar capabilities del dispositivo Android (cifrado con AES-256-GCM)
        val modelName = "${Build.MANUFACTURER} ${Build.MODEL}".trim()
        val helloBytes = ControlJsonBuilder.buildDeviceHello(
            modelName,
            cameraController.enumerateCameras()
        )
        sendPacketSafe(
            CamCraftProtocol.Packet(
                type = CamCraftProtocol.TYPE_CONTROL_JSON,
                flags = 0,
                timestampUs = System.nanoTime() / 1_000L,
                payload = helloBytes
            )
        )

        // 2. Habilitar streaming con fallback a 250 ms si el cliente no envía apply_settings inicial
        cameraController.setStreamingEnabled(true)
        cameraController.ensureStreamingAfterDelay(250L)
        audioStreamer.start()

        // 3. Hilo de telemetría periódica (1 Hz)
        val telemetryThread = Thread({
            while (serverRunning && !socket.isClosed) {
                try {
                    Thread.sleep(1000L)
                    sendTelemetry()
                } catch (_: InterruptedException) {
                    break
                }
            }
        }, "CamCraftTelemetry").also { it.start() }

        // 4. Bucle de lectura de comandos cifrados desde la PC
        var isFirstSettingsPacket = true
        try {
            while (serverRunning && !socket.isClosed) {
                val pkt = CamCraftProtocol.readEncryptedPacket(input, rxCipher)
                when (pkt.type) {
                    CamCraftProtocol.TYPE_PING -> {
                        sendPacketSafe(
                            CamCraftProtocol.Packet(
                                type = CamCraftProtocol.TYPE_PONG,
                                flags = 0,
                                timestampUs = pkt.timestampUs,
                                payload = ByteArray(0)
                            )
                        )
                    }
                    CamCraftProtocol.TYPE_CONTROL_JSON -> {
                        val json = JSONObject(String(pkt.payload, Charsets.UTF_8))
                        when (json.optString("type")) {
                            "apply_settings" -> {
                                val pcSettings = StreamSettings.fromJson(json)
                                val initial = isFirstSettingsPacket
                                isFirstSettingsPacket = false
                                val effective = onSettingsReceivedFromPc(pcSettings, initial)
                                audioStreamer.enabled = effective.audioEnabled
                                if (effective != pcSettings) {
                                    // El usuario había preconfigurado ajustes en el móvil antes de conectar:
                                    // sincronizar esos ajustes hacia la PC.
                                    sendPacketSafe(
                                        CamCraftProtocol.Packet(
                                            type = CamCraftProtocol.TYPE_CONTROL_JSON,
                                            flags = 0,
                                            timestampUs = System.nanoTime() / 1_000L,
                                            payload = effective.toApplySettingsJson()
                                        )
                                    )
                                }
                            }
                            "trigger_autofocus" -> cameraController.triggerAutofocus()
                            "request_keyframe" -> cameraController.requestKeyframe()
                        }
                    }
                }
            }
        } catch (_: Exception) {
        } finally {
            telemetryThread.interrupt()
            cameraController.setStreamingEnabled(false)
            audioStreamer.stop()
            closeActiveClient()
            onClientStateChanged(null)
        }
    }

    private fun sendTelemetry() {
        val batteryIntent = context.registerReceiver(
            null,
            IntentFilter(Intent.ACTION_BATTERY_CHANGED)
        )
        val level = batteryIntent?.getIntExtra(BatteryManager.EXTRA_LEVEL, -1) ?: -1
        val scale = batteryIntent?.getIntExtra(BatteryManager.EXTRA_SCALE, 100) ?: 100
        val pct = if (level >= 0 && scale > 0) ((level * 100) / scale) else 0
        val status = batteryIntent?.getIntExtra(BatteryManager.EXTRA_STATUS, -1) ?: -1
        val charging = status == BatteryManager.BATTERY_STATUS_CHARGING ||
            status == BatteryManager.BATTERY_STATUS_FULL
        val tempTenths = batteryIntent?.getIntExtra(BatteryManager.EXTRA_TEMPERATURE, 0) ?: 0

        val payload = ControlJsonBuilder.buildTelemetry(
            batteryPercent = pct,
            charging = charging,
            tempC = tempTenths / 10.0f,
            actualFps = cameraController.measuredFps,
            bitrateKbps = cameraController.measuredBitrateKbps
        )
        sendPacketSafe(
            CamCraftProtocol.Packet(
                type = CamCraftProtocol.TYPE_CONTROL_JSON,
                flags = 0,
                timestampUs = System.nanoTime() / 1_000L,
                payload = payload
            )
        )
    }

    private fun sendPacketSafe(packet: CamCraftProtocol.Packet) {
        synchronized(writeLock) {
            val out = activeOutput ?: return
            val cipher = activeTxCipher ?: return
            try {
                CamCraftProtocol.writeEncryptedPacket(out, packet, cipher)
            } catch (_: Exception) {
                activeOutput = null
                activeTxCipher = null
            }
        }
    }

    private fun closeActiveClient() {
        synchronized(writeLock) {
            activeOutput = null
            activeTxCipher = null
        }
        try {
            activeClient?.close()
        } catch (_: Exception) {
        }
        activeClient = null
    }
}
