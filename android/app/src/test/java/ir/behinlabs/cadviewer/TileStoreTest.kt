package ir.behinlabs.cadviewer

import java.io.File
import java.nio.file.Files
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TileStoreTest {
    @Test fun twoWritersOfOneTileLeaveAWholeTile() {
        val dir = Files.createTempDirectory("tiles").toFile()
        try {
            val target = File(dir, "1/2/3.png")
            target.parentFile!!.mkdirs()
            // Payloads of different lengths: a mixed or truncated file matches neither.
            val payloads = (0 until 8).map { k -> ByteArray(64 * 1024 + k * 997) { k.toByte() } }
            val pool = Executors.newFixedThreadPool(payloads.size)
            val start = CountDownLatch(1)
            repeat(20) {
                val jobs = payloads.map { p -> pool.submit { start.await(); keep(target, p) } }
                start.countDown()
                jobs.forEach { it.get(10, TimeUnit.SECONDS) }
                val got = target.readBytes()
                assertTrue("a whole payload", payloads.any { it.contentEquals(got) })
            }
            pool.shutdown()
            assertEquals(listOf("3.png"), target.parentFile!!.list()!!.toList())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test fun aBurstOfRequestsRunsTheJobOnce() {
        val queued = ArrayList<Runnable>()
        val c = Coalescer { queued += it }
        var runs = 0
        repeat(24) { c.request { runs++ } }
        assertEquals(1, queued.size)
        queued.removeAt(0).run()
        assertEquals(1, runs)
        // After it ran, a new request queues again.
        c.request { runs++ }
        assertEquals(1, queued.size)
        queued.removeAt(0).run()
        assertEquals(2, runs)
    }

    @Test fun aRequestWhileTheJobRunsQueuesAnother() {
        val queued = ArrayList<Runnable>()
        val c = Coalescer { queued += it }
        c.request { c.request {} }
        queued.removeAt(0).run()
        assertEquals(1, queued.size)
    }
}
