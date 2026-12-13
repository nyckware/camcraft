package com.camcraft.protocol

import org.json.JSONArray
import org.json.JSONObject
import java.io.DataInputStream
import java.io.OutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder

object CamCraftProtocol {
    val MAGIC = byteArrayOf('C'.code.toByte(), 'C'.code.toByte(), 'R'.code.toByte(), 'F'.code.toByte())
    const val VERSION: Byte = 1
    const val HEADER_LEN = 20
    const val DEFAULT_PORT = 7878
    const val MAX_PAYLOAD_LEN = 16 * 1024 * 1024

    const val TYPE_VIDEO_H264: Byte = 1
    const val TYPE_AUDIO_FRAME: Byte = 2
    const val TYPE_CONTROL_JSON: Byte = 3
    const val TYPE_PING: Byte = 4
    const val TYPE_PONG: Byte = 5
    const val TYPE_AUTH_SERVER_HELLO: Byte = 6
    const val TYPE_AUTH_CLIENT_HELLO: Byte = 7
    const val TYPE_AUTH_RESULT: Byte = 8

    const val FLAG_KEYFRAME: Int = 0x01
    const val FLAG_CODEC_CONFIG: Int = 0x02
    const val FLAG_AUDIO_OPUS: Int = 0x04
    const val FLAG_ENCRYPTED: Int = 0x80

    data class Packet(
        val type: Byte,
        val flags: Int,
        val timestampUs: Long,
        val payload: ByteArray
    )

    fun writePacket(out: OutputStream, packet: Packet) {
        val hdr = ByteBuffer.allocate(HEADER_LEN).order(ByteOrder.BIG_ENDIAN)
        hdr.put(MAGIC)
        hdr.put(VERSION)
        hdr.put(packet.type)
        hdr.put(packet.flags.toByte())
        hdr.put(0.toByte())
        hdr.putLong(packet.timestampUs)
        hdr.putInt(packet.payload.size)
        out.write(hdr.array())
        if (packet.payload.isNotEmpty()) {
            out.write(packet.payload)
        }
        out.flush()
    }

    fun writeEncryptedPacket(
        out: OutputStream,
        packet: Packet,
        txCipher: CamCraftCrypto.CipherChannel
    ) {
        val encryptedLen = packet.payload.size + CamCraftCrypto.AES_GCM_TAG_LEN
        val hdr = ByteBuffer.allocate(HEADER_LEN).order(ByteOrder.BIG_ENDIAN)
        hdr.put(MAGIC)
        hdr.put(VERSION)
        hdr.put(packet.type)
        hdr.put((packet.flags or FLAG_ENCRYPTED).toByte())
        hdr.put(0.toByte())
        hdr.putLong(packet.timestampUs)
        hdr.putInt(encryptedLen)
        val hdrBytes = hdr.array()
        val ciphertext = txCipher.encrypt(packet.payload, hdrBytes)
        out.write(hdrBytes)
        out.write(ciphertext)
        out.flush()
    }

    fun readEncryptedPacket(
        input: DataInputStream,
        rxCipher: CamCraftCrypto.CipherChannel
    ): Packet {
        val hdrBytes = ByteArray(HEADER_LEN)
        input.readFully(hdrBytes)
        for (i in 0 until 4) {
            if (hdrBytes[i] != MAGIC[i]) {
                throw IllegalArgumentException("Magic CCRF inválido")
            }
        }
        val buf = ByteBuffer.wrap(hdrBytes).order(ByteOrder.BIG_ENDIAN)
        buf.position(4)
        val ver = buf.get()
        if (ver != VERSION) {
            throw IllegalArgumentException("Versión CCRF no soportada: $ver")
        }
        val type = buf.get()
        val flags = buf.get().toInt() and 0xFF
        if ((flags and FLAG_ENCRYPTED) == 0) {
            throw SecurityException("Paquete sin cifrar rechazado")
        }
        buf.get() // reserved
        val ts = buf.long
        val len = buf.int
        if (len < CamCraftCrypto.AES_GCM_TAG_LEN || len > MAX_PAYLOAD_LEN) {
            throw IllegalArgumentException("Tamaño de payload cifrado inválido: $len")
        }
        val ciphertext = ByteArray(len)
        input.readFully(ciphertext)
        val plaintext = rxCipher.decrypt(ciphertext, hdrBytes)
        return Packet(type, flags and FLAG_ENCRYPTED.inv(), ts, plaintext)
    }

    fun readPacket(input: DataInputStream): Packet {
        val hdrBytes = ByteArray(HEADER_LEN)
        input.readFully(hdrBytes)
        for (i in 0 until 4) {
            if (hdrBytes[i] != MAGIC[i]) {
                throw IllegalArgumentException("Magic CCRF inválido")
            }
        }
        val buf = ByteBuffer.wrap(hdrBytes).order(ByteOrder.BIG_ENDIAN)
        buf.position(4)
        val ver = buf.get()
        if (ver != VERSION) {
            throw IllegalArgumentException("Versión CCRF no soportada: $ver")
        }
        val type = buf.get()
        val flags = buf.get().toInt() and 0xFF
        buf.get() // reserved
        val ts = buf.long
        val len = buf.int
        if (len < 0 || len > MAX_PAYLOAD_LEN) {
            throw IllegalArgumentException("Tamaño de payload inválido: $len")
        }
        val payload = ByteArray(len)
        if (len > 0) {
            input.readFully(payload)
        }
        return Packet(type, flags, ts, payload)
    }
}

data class CameraDescriptor(
    val id: String,
    val name: String,
    val facing: String,
    val maxZoom: Float,
    val hasFlash: Boolean,
    val resolutions: List<String>
)

data class StreamSettings(
    val cameraId: String = "0",
    val width: Int = 1280,
    val height: Int = 720,
    val fps: Int = 30,
    val bitrateKbps: Int = 4000,
    val zoom: Float = 1.0f,
    val torch: Boolean = false,
    val autoFocus: Boolean = true,
    val exposureEv: Int = 0,
    val rotationDeg: Int = 0,
    val mirrorHorizontal: Boolean = false,
    val mirrorVertical: Boolean = false,
    val audioEnabled: Boolean = true,
    val whiteBalance: String = "auto",
    val videoStabilization: Boolean = true,
    val blackScreen: Boolean = false
) {
    fun toApplySettingsJson(): ByteArray {
        return JSONObject()
            .put("type", "apply_settings")
            .put("camera_id", cameraId)
            .put("width", width)
            .put("height", height)
            .put("fps", fps)
            .put("bitrate_kbps", bitrateKbps)
            .put("zoom", zoom.toDouble())
            .put("torch", torch)
            .put("auto_focus", autoFocus)
            .put("exposure_ev", exposureEv)
            .put("rotation_deg", rotationDeg)
            .put("mirror_horizontal", mirrorHorizontal)
            .put("mirror_vertical", mirrorVertical)
            .put("audio_enabled", audioEnabled)
            .put("white_balance", whiteBalance)
            .put("video_stabilization", videoStabilization)
            .put("black_screen", blackScreen)
            .toString()
            .toByteArray(Charsets.UTF_8)
    }

    companion object {
        fun fromJson(obj: JSONObject): StreamSettings = StreamSettings(
            cameraId = obj.optString("camera_id", "0"),
            width = obj.optInt("width", 1280),
            height = obj.optInt("height", 720),
            fps = obj.optInt("fps", 30),
            bitrateKbps = obj.optInt("bitrate_kbps", 4000),
            zoom = obj.optDouble("zoom", 1.0).toFloat(),
            torch = obj.optBoolean("torch", false),
            autoFocus = obj.optBoolean("auto_focus", true),
            exposureEv = obj.optInt("exposure_ev", 0),
            rotationDeg = obj.optInt("rotation_deg", 0),
            mirrorHorizontal = obj.optBoolean("mirror_horizontal", false),
            mirrorVertical = obj.optBoolean("mirror_vertical", false),
            audioEnabled = obj.optBoolean("audio_enabled", true),
            whiteBalance = obj.optString("white_balance", "auto"),
            videoStabilization = obj.optBoolean("video_stabilization", true),
            blackScreen = obj.optBoolean("black_screen", false)
        )
    }
}

object ControlJsonBuilder {
    fun buildDeviceHello(deviceModel: String, cameras: List<CameraDescriptor>): ByteArray {
        val camArr = JSONArray()
        for (c in cameras) {
            val resArr = JSONArray()
            c.resolutions.forEach { resArr.put(it) }
            camArr.put(
                JSONObject()
                    .put("id", c.id)
                    .put("name", c.name)
                    .put("facing", c.facing)
                    .put("max_zoom", c.maxZoom.toDouble())
                    .put("has_flash", c.hasFlash)
                    .put("resolutions", resArr)
            )
        }
        return JSONObject()
            .put("type", "device_hello")
            .put("device_model", deviceModel)
            .put("protocol_version", 1)
            .put("cameras", camArr)
            .toString()
            .toByteArray(Charsets.UTF_8)
    }

    fun buildTelemetry(
        batteryPercent: Int,
        charging: Boolean,
        tempC: Float,
        actualFps: Float,
        bitrateKbps: Int
    ): ByteArray {
        return JSONObject()
            .put("type", "telemetry")
            .put("battery_percent", batteryPercent)
            .put("charging", charging)
            .put("device_temp_c", tempC.toDouble())
            .put("actual_fps", actualFps.toDouble())
            .put("video_bitrate_kbps", bitrateKbps)
            .toString()
            .toByteArray(Charsets.UTF_8)
    }
}
