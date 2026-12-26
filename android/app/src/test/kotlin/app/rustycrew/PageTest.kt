package app.rustycrew

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageTest {
    @Test
    fun `only scripts written in the page get a hash`() {
        val page = "<script src=\"/a.js\"></script><script type=\"module\">é\n</script>"
        val policy = contentPolicy(page)
        assertEquals(1, Regex("'sha256-").findAll(policy).count())
        assertTrue(policy.contains("connect-src 'self'"))
        assertFalse(contentPolicy("<script src=/a.js></script>").contains("sha256"))
        assertTrue(contentPolicy("<script>x</script><script>x</script>").contains("sha256-LXEWQrcmsEQBYnyp+6wy9chTD7GQPMTbAiWHF5IaSIE='"))
    }

    @Test
    fun `the page says whose it is`() {
        val meta = { key: String -> "<head><meta name=\"rustycrew-machine\" content=\"$key\" />" }
        val page = "<html><head><title>é</title></head><pre><head></pre>"
        assertEquals("<html>${meta("0af9")}<title>é</title></head><pre><head></pre>", pageOf("0af9", page))
        assertEquals("${meta("ab")}", pageOf("a\">b", "<head>"))
        assertEquals(contentPolicy("<head><script>x</script>"), contentPolicy(pageOf("ab", "<head><script>x</script>")))
    }

    private fun message(length: Int, rest: ByteArray) =
        byteArrayOf(SAVE, 0, 0, 0, length.toByte()) + rest

    @Test
    fun `a file comes with its name`() {
        val file = PageFile.read(message(2, "é!".toByteArray()))!!
        assertEquals("é", file.name)
        assertArrayEquals("!".toByteArray(), file.message.copyOfRange(file.start, file.message.size))
        assertEquals("file", PageFile.read(message(0, ByteArray(0)))!!.name)
        assertEquals(6, PageFile.read(message(1, "a".toByteArray()))!!.start)
    }

    @Test
    fun `a message cut short is not a file`() {
        assertNull(PageFile.read(message(2, "a".toByteArray())))
        assertNull(PageFile.read(byteArrayOf(SAVE, 0, 0, 0)))
        assertNull(PageFile.read(byteArrayOf(SAVE, -1, -1, -1, -1)))
    }
}
