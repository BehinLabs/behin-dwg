package ir.behinlabs.cadviewer

/**
 * When the ID Point asks for a snap: only for a probe (where it points, the
 * view, the scene) not answered yet, one query at a time and at most one per
 * [intervalMs]. A probe that stays put costs nothing once answered.
 * UI thread only.
 */
internal class SnapGate<K>(private val intervalMs: Long = 50) {
    private var answered: K? = null
    private var hasAnswer = false
    private var busy = false
    private var nextAt = Long.MIN_VALUE

    /** Whether `key` has its answer: a result for it is shown. */
    fun isAnswered(key: K): Boolean = hasAnswer && answered == key

    /** Whether to query for `key` now; if so, the gate is busy until [finish]. */
    fun tryStart(key: K, now: Long): Boolean {
        if (busy || isAnswered(key) || now < nextAt) return false
        busy = true
        nextAt = now + intervalMs
        return true
    }

    /** The query ended; `key` is answered when its result is kept (null: dropped as stale). */
    fun finish(key: K?) {
        busy = false
        if (key != null) {
            answered = key
            hasAnswer = true
        }
    }
}
