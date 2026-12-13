package com.camcraft.protocol

import java.math.BigInteger
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.KeyFactory
import java.security.KeyPairGenerator
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec
import java.security.spec.ECParameterSpec
import java.security.spec.ECPoint
import java.security.spec.ECPublicKeySpec
import javax.crypto.Cipher
import javax.crypto.KeyAgreement
import javax.crypto.Mac
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

object CamCraftCrypto {
    const val PUBKEY_UNCOMPRESSED_LEN = 65
    const val HANDSHAKE_NONCE_LEN = 16
    const val PROOF_LEN = 32
    const val AES_GCM_TAG_LEN = 16

    val DIR_SERVER_TO_CLIENT = byteArrayOf('S'.code.toByte(), '2'.code.toByte(), 'C'.code.toByte(), 0)
    val DIR_CLIENT_TO_SERVER = byteArrayOf('C'.code.toByte(), '2'.code.toByte(), 'S'.code.toByte(), 0)

    private val secureRandom = SecureRandom()

    fun generateRandomPin(): String {
        val num = secureRandom.nextInt(1_000_000)
        return String.format("%06d", num)
    }

    private fun hmacSha256(key: ByteArray, vararg parts: ByteArray): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(key, "HmacSHA256"))
        for (p in parts) {
            mac.update(p)
        }
        return mac.doFinal()
    }

    private fun toFixed32(value: BigInteger): ByteArray {
        val raw = value.toByteArray()
        val out = ByteArray(32)
        if (raw.size >= 32) {
            System.arraycopy(raw, raw.size - 32, out, 0, 32)
        } else {
            System.arraycopy(raw, 0, out, 32 - raw.size, raw.size)
        }
        return out
    }

    private fun encodeUncompressedPoint(pub: ECPublicKey): ByteArray {
        val out = ByteArray(PUBKEY_UNCOMPRESSED_LEN)
        out[0] = 0x04
        System.arraycopy(toFixed32(pub.w.affineX), 0, out, 1, 32)
        System.arraycopy(toFixed32(pub.w.affineY), 0, out, 33, 32)
        return out
    }

    private fun decodeUncompressedPoint(bytes: ByteArray, params: ECParameterSpec): ECPublicKey {
        require(bytes.size == PUBKEY_UNCOMPRESSED_LEN && bytes[0] == 0x04.toByte()) {
            "Clave pública P-256 inválida"
        }
        val x = BigInteger(1, bytes.copyOfRange(1, 33))
        val y = BigInteger(1, bytes.copyOfRange(33, 65))
        val spec = ECPublicKeySpec(ECPoint(x, y), params)
        return KeyFactory.getInstance("EC").generatePublic(spec) as ECPublicKey
    }

    class CipherChannel(keyBytes: ByteArray, private val dirPrefix: ByteArray) {
        private val keySpec = SecretKeySpec(keyBytes, "AES")
        private var seq: Long = 0L

        private fun nextNonce(): ByteArray {
            val buf = ByteBuffer.allocate(12).order(ByteOrder.BIG_ENDIAN)
            buf.put(dirPrefix)
            buf.putLong(seq)
            seq += 1L
            return buf.array()
        }

        fun encrypt(plaintext: ByteArray, aad: ByteArray): ByteArray {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, keySpec, GCMParameterSpec(128, nextNonce()))
            cipher.updateAAD(aad)
            return cipher.doFinal(plaintext)
        }

        fun decrypt(ciphertext: ByteArray, aad: ByteArray): ByteArray {
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, keySpec, GCMParameterSpec(128, nextNonce()))
            cipher.updateAAD(aad)
            return cipher.doFinal(ciphertext)
        }
    }

    class ServerHandshakeResult(
        val authResultPayload: ByteArray,
        val txCipherS2C: CipherChannel,
        val rxCipherC2S: CipherChannel
    )

    class ServerHandshake {
        private val keyPair = KeyPairGenerator.getInstance("EC").apply {
            initialize(ECGenParameterSpec("secp256r1"), secureRandom)
        }.generateKeyPair()

        private val serverPub = keyPair.public as ECPublicKey
        private val serverPubBytes = encodeUncompressedPoint(serverPub)
        private val serverNonce = ByteArray(HANDSHAKE_NONCE_LEN).also { secureRandom.nextBytes(it) }

        val serverHelloPayload: ByteArray = serverPubBytes + serverNonce

        /**
         * Verifica `AuthClientHello` (`C_pub[65] || client_nonce[16] || client_proof[32]`) usando el PIN.
         * Devuelve `null` si el PIN no coincide o el paquete es inválido.
         */
        fun verifyClientHello(clientHello: ByteArray, expectedPin: String): ServerHandshakeResult? {
            if (clientHello.size != PUBKEY_UNCOMPRESSED_LEN + HANDSHAKE_NONCE_LEN + PROOF_LEN) {
                return null
            }
            val cPubBytes = clientHello.copyOfRange(0, PUBKEY_UNCOMPRESSED_LEN)
            val cNonce = clientHello.copyOfRange(
                PUBKEY_UNCOMPRESSED_LEN,
                PUBKEY_UNCOMPRESSED_LEN + HANDSHAKE_NONCE_LEN
            )
            val cProof = clientHello.copyOfRange(
                PUBKEY_UNCOMPRESSED_LEN + HANDSHAKE_NONCE_LEN,
                clientHello.size
            )

            val clientPub = try {
                decodeUncompressedPoint(cPubBytes, serverPub.params)
            } catch (_: Exception) {
                return null
            }

            val rawShared = KeyAgreement.getInstance("ECDH").run {
                init(keyPair.private)
                doPhase(clientPub, true)
                generateSecret()
            }
            val shared32 = if (rawShared.size == 32) {
                rawShared
            } else {
                toFixed32(BigInteger(1, rawShared))
            }

            val pinBytes = expectedPin.trim().toByteArray(Charsets.UTF_8)
            val masterKey = hmacSha256(
                shared32,
                "camcraft-v2".toByteArray(Charsets.UTF_8),
                pinBytes,
                serverNonce,
                cNonce
            )
            val expectedClientProof = hmacSha256(
                masterKey,
                "client-auth".toByteArray(Charsets.UTF_8),
                cPubBytes,
                serverPubBytes
            )
            if (!MessageDigest.isEqual(cProof, expectedClientProof)) {
                return null
            }

            val keyS2C = hmacSha256(masterKey, "s2c-aes256".toByteArray(Charsets.UTF_8))
            val keyC2S = hmacSha256(masterKey, "c2s-aes256".toByteArray(Charsets.UTF_8))
            val serverProof = hmacSha256(
                masterKey,
                "server-auth".toByteArray(Charsets.UTF_8),
                serverPubBytes,
                cPubBytes
            )

            val resultPayload = ByteArray(1 + PROOF_LEN)
            resultPayload[0] = 1
            System.arraycopy(serverProof, 0, resultPayload, 1, PROOF_LEN)

            return ServerHandshakeResult(
                authResultPayload = resultPayload,
                txCipherS2C = CipherChannel(keyS2C, DIR_SERVER_TO_CLIENT),
                rxCipherC2S = CipherChannel(keyC2S, DIR_CLIENT_TO_SERVER)
            )
        }
    }
}
