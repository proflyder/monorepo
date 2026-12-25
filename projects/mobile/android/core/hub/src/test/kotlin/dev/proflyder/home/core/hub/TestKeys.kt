package dev.proflyder.home.core.hub

import java.io.ByteArrayInputStream
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.security.spec.ECGenParameterSpec

internal object TestKeys {
    private const val SEQUENCE = 0x30
    private const val INTEGER = 0x02
    private const val BIT_STRING = 0x03
    private const val SET = 0x31
    private const val UTF8 = 0x0c
    private const val UTC_TIME = 0x17
    private val ECDSA_SHA256 = der(SEQUENCE, bytes(0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x02))

    private val name = der(SEQUENCE, der(SET, der(SEQUENCE, bytes(0x06, 0x03, 0x55, 0x04, 0x03) + der(UTF8, "test".toByteArray()))))

    fun identity(): ChannelIdentity {
        val pair = keyPair()
        return ChannelIdentity(selfSigned(pair), pair.private)
    }

    private fun keyPair(): KeyPair = KeyPairGenerator.getInstance("EC").run {
        initialize(ECGenParameterSpec("secp256r1"))
        generateKeyPair()
    }

    private fun selfSigned(pair: KeyPair): X509Certificate {
        val expired = der(SEQUENCE, der(UTC_TIME, "000101000000Z".toByteArray()) + der(UTC_TIME, "000102000000Z".toByteArray()))
        val body = der(
            SEQUENCE,
            der(INTEGER, bytes(1)) + ECDSA_SHA256 + name + expired + name + pair.public.encoded,
        )
        val signature = Signature.getInstance("SHA256withECDSA").run {
            initSign(pair.private)
            update(body)
            sign()
        }
        val certificate = der(SEQUENCE, body + ECDSA_SHA256 + der(BIT_STRING, bytes(0) + signature))
        return CertificateFactory.getInstance("X.509")
            .generateCertificate(ByteArrayInputStream(certificate)) as X509Certificate
    }

    private fun der(tag: Int, content: ByteArray): ByteArray = bytes(tag) + length(content.size) + content

    private fun length(size: Int): ByteArray = when {
        size < 0x80 -> bytes(size)
        size < 0x100 -> bytes(0x81, size)
        else -> bytes(0x82, size shr 8, size and 0xff)
    }

    private fun bytes(vararg values: Int): ByteArray = ByteArray(values.size) { values[it].toByte() }
}
