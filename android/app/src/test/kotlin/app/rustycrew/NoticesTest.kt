package app.rustycrew

import app.rustycrew.core.WatchState
import app.rustycrew.core.Watched
import org.junit.Assert.assertEquals
import org.junit.Test

class NoticesTest {
    private fun watched(name: String, state: WatchState) = Watched(name, name, state, null)

    @Test
    fun `only machines that do not answer are named`() {
        assertEquals(Summary(0, 0, emptyList()), Summary.of(emptyList()))
        val machines = listOf(
            watched("a", WatchState.Watching),
            watched("b", WatchState.Connecting),
            watched("c", WatchState.Waiting("off")),
            watched("d", WatchState.Ended("not approved")),
        )
        assertEquals(Summary(4, 2, listOf("c", "d")), Summary.of(machines))
    }
}
