package app.rustycrew

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream

private const val ABC = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"

class PhoneTest {
    @get:Rule
    val folder = TemporaryFolder()

    @Test
    fun `the app locks after a whole minute away and not between two screens`() {
        val absence = Absence(60)
        assertFalse(absence.end(0))
        // The next screen comes before the first goes.
        assertFalse(absence.end(10))
        absence.begin(11)
        assertFalse(absence.end(500))
        absence.begin(501)
        absence.begin(600)
        assertFalse(absence.end(659))
        absence.begin(1000)
        assertTrue(absence.end(1060))
        absence.begin(1061)
        assertFalse(absence.end(1062))
    }

    @Test
    fun `a check is due once a day, and when the clock went back`() {
        val day = 24 * 60 * 60 * 1000L
        assertTrue(isDue(day * 20_000, 0))
        assertFalse(isDue(5, 5))
        assertFalse(isDue(day + 4, 5))
        assertTrue(isDue(day + 5, 5))
        assertTrue(isDue(4, 5))
    }

    @Test
    fun `a title is written once`() {
        assertEquals("a\nhttp://x", sharedText("a", "http://x"))
        assertEquals("a b", sharedText("a", "a b"))
        assertEquals("a", sharedText("a", ""))
        assertEquals("b", sharedText("", "b"))
        assertEquals("", sharedText("", ""))
    }

    @Test
    fun `only the files of the share have an address`() {
        assertEquals(0, position("id/0", "id", 1))
        for (path in listOf("id/1", "id/-1", "id/", "id/0/..", "id", "other/0", "id/../../x")) {
            assertNull(path, position(path, "id", 1))
        }
    }

    private fun copy(size: Int, most: Long, open: (() -> InputStream?)? = null): Pair<Copied, File> {
        val file = File(folder.root, "file")
        val source = open ?: { ByteArrayInputStream(ByteArray(size)) }
        return runBlocking { copyTo(file, most, source) } to file
    }

    @Test
    fun `a file is copied up to the limit and not one byte more`() {
        for (size in listOf(0, 1, 100_000)) {
            val (copied, file) = copy(size, 100_000)
            assertEquals(Copied.WHOLE, copied)
            assertEquals(size.toLong(), file.length())
        }
        val (copied, file) = copy(100_001, 100_000)
        assertEquals(Copied.TOO_LARGE, copied)
        assertFalse(file.exists())
    }

    @Test
    fun `an app that gives nothing or fails is told apart`() {
        assertEquals(Copied.FAILED, copy(0, 1) { null }.first)
        assertEquals(Copied.FAILED, copy(0, 1) { throw IOException("gone") }.first)
        assertEquals(Copied.FAILED, copy(0, 1) { throw SecurityException("no") }.first)
    }

    private fun hash(text: String, size: Long): String = runBlocking {
        val to = ByteArrayOutputStream()
        text.byteInputStream().copyWithHash(to, size) {}.also { assertEquals(text, to.toString()) }
    }

    @Test
    fun `a download has the announced size, and its hash is known`() {
        assertEquals(ABC, hash("abc", 3))
        assertThrows(IOException::class.java) { hash("abc", 2) }
        assertThrows(IOException::class.java) { hash("abc", 4) }
        assertEquals("ab", "ab".byteInputStream().readAtMost(2))
        assertThrows(IOException::class.java) { "abc".byteInputStream().readAtMost(2) }
    }
}
