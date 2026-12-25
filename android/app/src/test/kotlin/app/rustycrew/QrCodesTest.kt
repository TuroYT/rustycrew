package app.rustycrew

import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

private const val LINK = "http://192.168.1.4:4577/#pair=7K2M-9QXD-0HTR"

class QrCodesTest {
    /** A camera's plane: lines longer than the picture, and the last one cut at its end. */
    private fun picture(stride: Int, dark: Byte, light: Byte): ByteArray {
        val code = QRCodeWriter().encode(LINK, BarcodeFormat.QR_CODE, 200, 200)
        val grey = ByteArray(stride * 199 + 200) { 0x55 }
        for (y in 0 until 200) for (x in 0 until 200) {
            grey[y * stride + x] = if (code[x, y]) dark else light
        }
        return grey
    }

    @Test
    fun `a code is read, also in reverse`() {
        assertEquals(LINK, readQrCode(picture(200, 10, 0xE0.toByte()), 200, 200, 200))
        assertEquals(LINK, readQrCode(picture(256, 0xE0.toByte(), 10), 256, 200, 200))
    }

    @Test
    fun `a picture without a code gives nothing`() {
        assertNull(readQrCode(ByteArray(200 * 200) { 0x55 }, 200, 200, 200))
    }
}
