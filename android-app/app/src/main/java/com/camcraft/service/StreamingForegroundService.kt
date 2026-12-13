package com.camcraft.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import com.camcraft.MainActivity
import com.camcraft.protocol.CamCraftProtocol

class StreamingForegroundService : Service() {

    companion object {
        const val ACTION_START = "com.camcraft.action.START"
        const val ACTION_STOP = "com.camcraft.action.STOP"
        private const val CHANNEL_ID = "camcraft_streaming"
        private const val NOTIFICATION_ID = 1001

        val isRunning = CamCraftSession.isServerRunning
        val connectedPeer = CamCraftSession.connectedPeer
    }

    private var wakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopStreaming()
                stopSelf()
                return START_NOT_STICKY
            }
            else -> startStreaming()
        }
        return START_STICKY
    }

    private fun startStreaming() {
        createNotificationChannel()
        val lang = CamCraftSession.language.value
        val waitingText = lang.pick(
            "Esperando conexión en puerto ${CamCraftProtocol.DEFAULT_PORT}...",
            "Waiting for connection on port ${CamCraftProtocol.DEFAULT_PORT}..."
        )
        val notification = buildNotification(waitingText)

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_CAMERA or
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }

        if (wakeLock?.isHeld != true) {
            val pm = getSystemService(POWER_SERVICE) as PowerManager
            wakeLock = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "CamCraft::StreamingWakeLock")
                .apply { acquire() }
        }

        CamCraftSession.startServer(applicationContext) { peer ->
            val l = CamCraftSession.language.value
            val text = if (peer != null) {
                l.pick(
                    "Transmitiendo cámara y audio a $peer",
                    "Streaming camera and audio to $peer"
                )
            } else {
                l.pick(
                    "Esperando conexión en puerto ${CamCraftProtocol.DEFAULT_PORT}...",
                    "Waiting for connection on port ${CamCraftProtocol.DEFAULT_PORT}..."
                )
            }
            val nm = getSystemService(NOTIFICATION_SERVICE) as NotificationManager
            nm.notify(NOTIFICATION_ID, buildNotification(text))
        }
    }

    private fun stopStreaming() {
        CamCraftSession.stopServer()
        try {
            if (wakeLock?.isHeld == true) {
                wakeLock?.release()
            }
        } catch (_: Exception) {
        }
        wakeLock = null
        stopForeground(STOP_FOREGROUND_REMOVE)
    }

    override fun onDestroy() {
        stopStreaming()
        super.onDestroy()
    }

    private fun createNotificationChannel() {
        val nm = getSystemService(NOTIFICATION_SERVICE) as NotificationManager
        val channel = NotificationChannel(
            CHANNEL_ID,
            "CamCraft Streaming",
            NotificationManager.IMPORTANCE_LOW
        )
        nm.createNotificationChannel(channel)
    }

    private fun buildNotification(statusText: String): Notification {
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE
        )
        val title = CamCraftSession.language.value.pick("CamCraft Activo", "CamCraft Active")
        return Notification.Builder(this, CHANNEL_ID)
            .setContentTitle(title)
            .setContentText(statusText)
            .setSmallIcon(android.R.drawable.ic_menu_camera)
            .setContentIntent(openIntent)
            .setOngoing(true)
            .build()
    }
}
