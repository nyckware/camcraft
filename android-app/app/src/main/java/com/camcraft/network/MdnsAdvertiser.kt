package com.camcraft.network

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.util.Log

/**
 * Anuncia el servidor CamCraft en la red local mediante mDNS/NSD (`_camcraft._tcp.`)
 * para que la app de PC detecte el teléfono automáticamente sin escribir IPs.
 */
class MdnsAdvertiser(context: Context) {
    companion object {
        private const val TAG = "CamCraftMdns"
        private const val SERVICE_TYPE = "_camcraft._tcp."
    }

    private val nsdManager = context.applicationContext.getSystemService(Context.NSD_SERVICE) as? NsdManager
    private var registrationListener: NsdManager.RegistrationListener? = null

    @Synchronized
    fun start(port: Int) {
        stop()
        val mgr = nsdManager ?: return
        val serviceInfo = NsdServiceInfo().apply {
            serviceName = "CamCraft-${Build.MODEL}".take(60)
            serviceType = SERVICE_TYPE
            this.port = port
        }

        val listener = object : NsdManager.RegistrationListener {
            override fun onServiceRegistered(info: NsdServiceInfo) {
                Log.i(TAG, "Servicio mDNS registrado: ${info.serviceName} en puerto $port")
            }

            override fun onRegistrationFailed(info: NsdServiceInfo, errorCode: Int) {
                Log.w(TAG, "Error registrando mDNS: $errorCode")
            }

            override fun onServiceUnregistered(info: NsdServiceInfo) {
                Log.i(TAG, "Servicio mDNS detenido")
            }

            override fun onUnregistrationFailed(info: NsdServiceInfo, errorCode: Int) = Unit
        }

        try {
            mgr.registerService(serviceInfo, NsdManager.PROTOCOL_DNS_SD, listener)
            registrationListener = listener
        } catch (e: Exception) {
            Log.w(TAG, "No se pudo iniciar NsdManager: ${e.message}")
        }
    }

    @Synchronized
    fun stop() {
        val mgr = nsdManager ?: return
        val listener = registrationListener ?: return
        registrationListener = null
        try {
            mgr.unregisterService(listener)
        } catch (_: Exception) {
        }
    }
}
