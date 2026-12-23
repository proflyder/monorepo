package dev.proflyder.home.core.text

import org.junit.Assert.assertEquals
import org.junit.Test

class Utf8LimitTest {
    @Test
    fun aCharacterThatDoesNotFitIsDroppedWhole() {
        val phone = String(Character.toChars(0x1F4F1))
        assertEquals("Pixel$phone", "Pixel$phone".takeUtf8Bytes(9))
        (5..8).forEach { limit -> assertEquals("Pixel", "Pixel$phone".takeUtf8Bytes(limit)) }
        assertEquals("", phone.takeUtf8Bytes(3))
        assertEquals("a", "a\u00e9".takeUtf8Bytes(2))
    }
}
