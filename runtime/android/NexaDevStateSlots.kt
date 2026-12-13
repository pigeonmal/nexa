package __NEXA_PACKAGE__

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import java.util.concurrent.ConcurrentHashMap

/** State storage uses a plain concurrent index and observable per-value slots.
 * Looking up or changing one state value therefore does not invalidate readers
 * of unrelated entries through a snapshot map.
 */
internal class NexaDevStateSlots {
    private sealed interface Slot {
        fun read(): Any
        fun update(next: Any): Boolean

        class IntSlot(initial: Int) : Slot {
            private var value by mutableIntStateOf(initial)
            override fun read(): Any = value
            override fun update(next: Any): Boolean {
                if (next !is Int) return false
                value = next
                return true
            }
        }

        class LongSlot(initial: Long) : Slot {
            private var value by mutableLongStateOf(initial)
            override fun read(): Any = value
            override fun update(next: Any): Boolean {
                if (next !is Long) return false
                value = next
                return true
            }
        }

        class FloatSlot(initial: Float) : Slot {
            private var value by mutableFloatStateOf(initial)
            override fun read(): Any = value
            override fun update(next: Any): Boolean {
                if (next !is Float) return false
                value = next
                return true
            }
        }

        class DoubleSlot(initial: Double) : Slot {
            private var value by mutableDoubleStateOf(initial)
            override fun read(): Any = value
            override fun update(next: Any): Boolean {
                if (next !is Double) return false
                value = next
                return true
            }
        }

        class ReferenceSlot(initial: Any) : Slot {
            private var value by mutableStateOf(initial)
            override fun read(): Any = value
            override fun update(next: Any): Boolean {
                if (next is Int || next is Long || next is Float || next is Double) return false
                value = next
                return true
            }
        }
    }

    private val slots = ConcurrentHashMap<String, Slot>()
    val keys: Set<String> get() = slots.keys
    operator fun get(key: String): Any? = slots[key]?.read()

    operator fun set(key: String, value: Any) {
        if (slots[key]?.update(value) == true) return
        slots[key] = when (value) {
            is Int -> Slot.IntSlot(value)
            is Long -> Slot.LongSlot(value)
            is Float -> Slot.FloatSlot(value)
            is Double -> Slot.DoubleSlot(value)
            else -> Slot.ReferenceSlot(value)
        }
    }

    fun containsKey(key: String): Boolean = slots.containsKey(key)
    fun remove(key: String) { slots.remove(key) }
    fun clear() { slots.clear() }
    fun putAll(values: Map<String, Any>) {
        for ((key, value) in values) this[key] = value
    }
    fun snapshot(): Map<String, Any> = slots.entries.associate { (key, slot) -> key to slot.read() }
}
