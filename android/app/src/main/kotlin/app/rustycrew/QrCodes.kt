package app.rustycrew

import com.google.zxing.BinaryBitmap
import com.google.zxing.LuminanceSource
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader

/** The text of a QR code in a grey picture, whose lines are `stride` bytes apart. */
fun readQrCode(grey: ByteArray, stride: Int, width: Int, height: Int): String? {
    val picture = PlanarYUVLuminanceSource(grey, stride, height, 0, 0, width, height, false)
    // A terminal with a dark background shows the code in reverse.
    return decode(picture) ?: decode(picture.invert())
}

private fun decode(picture: LuminanceSource): String? = try {
    QRCodeReader().decode(BinaryBitmap(HybridBinarizer(picture))).text
} catch (_: ReaderException) {
    null
}
