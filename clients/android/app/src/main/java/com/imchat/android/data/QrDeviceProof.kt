package com.imchat.android.data

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyPairGenerator
import java.security.KeyStore
import java.security.MessageDigest
import java.security.PrivateKey
import java.security.Signature
import java.security.interfaces.ECPublicKey
import java.security.spec.ECGenParameterSpec

internal object QrDeviceProof {
    @Synchronized
    fun sign(origin: String, token: String, challenge: String): Pair<String, String> {
        val hash = MessageDigest.getInstance("SHA-256").digest(origin.toByteArray(Charsets.UTF_8))
        val alias = "imchat_qr_" + encode(hash)
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        if (!store.containsAlias(alias)) {
            val generator = KeyPairGenerator.getInstance(KeyProperties.KEY_ALGORITHM_EC, "AndroidKeyStore")
            generator.initialize(
                KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_SIGN)
                    .setAlgorithmParameterSpec(ECGenParameterSpec("secp256r1"))
                    .setDigests(KeyProperties.DIGEST_SHA256)
                    .build(),
            )
            generator.generateKeyPair()
        }
        val publicKey = store.getCertificate(alias).publicKey as ECPublicKey
        val uncompressed = byteArrayOf(4) + coordinate(publicKey.w.affineX.toByteArray()) +
            coordinate(publicKey.w.affineY.toByteArray())
        val proof = Signature.getInstance("SHA256withECDSA").run {
            initSign(store.getKey(alias, null) as PrivateKey)
            update("IM-Chat QR approval v1\n$token\n$challenge".toByteArray(Charsets.UTF_8))
            sign()
        }
        return encode(uncompressed) to encode(proof)
    }

    private fun coordinate(value: ByteArray): ByteArray {
        val unsigned = if (value.size == 33 && value.first() == 0.toByte()) value.copyOfRange(1, 33) else value
        require(unsigned.size <= 32)
        return ByteArray(32 - unsigned.size) + unsigned
    }

    private fun encode(bytes: ByteArray): String =
        Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
}
