package com.camcraft.capture

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder

/**
 * Captura audio del micrófono en PCM 16-bit Little-Endian (48 kHz, mono) en bloques de 20 ms
 * para mínima latencia hacia el micrófono virtual de la PC.
 */
class AudioStreamer(
    private val onAudioChunk: (pcmBytes: ByteArray, ptsUs: Long) -> Unit
) {
    @Volatile
    private var running = false
    @Volatile
    var enabled = true
    private var workerThread: Thread? = null

    @SuppressLint("MissingPermission")
    fun start() {
        if (running) return
        val sampleRate = 48_000
        val channelConfig = AudioFormat.CHANNEL_IN_MONO
        val encoding = AudioFormat.ENCODING_PCM_16BIT
        // 20 ms @ 48 kHz mono 16-bit = 960 muestras = 1920 bytes
        val frameBytes = 1920
        val minBuf = AudioRecord.getMinBufferSize(sampleRate, channelConfig, encoding)
            .coerceAtLeast(frameBytes * 2)

        val record = AudioRecord(
            MediaRecorder.AudioSource.MIC,
            sampleRate,
            channelConfig,
            encoding,
            minBuf
        )
        if (record.state != AudioRecord.STATE_INITIALIZED) {
            record.release()
            return
        }

        running = true
        workerThread = Thread({
            val buf = ByteArray(frameBytes)
            try {
                record.startRecording()
                while (running) {
                    val read = record.read(buf, 0, buf.size)
                    if (read > 0 && enabled) {
                        val copy = if (read == buf.size) buf.clone() else buf.copyOf(read)
                        val ptsUs = System.nanoTime() / 1_000L
                        onAudioChunk(copy, ptsUs)
                    }
                }
            } catch (_: Exception) {
            } finally {
                try {
                    record.stop()
                } catch (_: Exception) {
                }
                record.release()
            }
        }, "CamCraftAudioThread").also { it.start() }
    }

    fun stop() {
        running = false
        workerThread?.join(500)
        workerThread = null
    }
}
