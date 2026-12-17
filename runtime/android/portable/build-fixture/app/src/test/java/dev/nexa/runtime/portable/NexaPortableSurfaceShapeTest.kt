package dev.nexa.runtime.portable

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Test

class NexaPortableSurfaceShapeTest {
    @Test
    fun unsetCornersRemainRectangularAndTopAloneAppliesToAllCorners() {
        assertSame(RectangleShape, portableSurfaceCornerShape(null, null))
        assertEquals(RoundedCornerShape(8.dp), portableSurfaceCornerShape(8.0, null))
    }

    @Test
    fun bottomCornersDoNotChangeTopCorners() {
        assertEquals(
            RoundedCornerShape(topStart = 0.dp, topEnd = 0.dp, bottomEnd = 12.dp, bottomStart = 12.dp),
            portableSurfaceCornerShape(null, 12.0),
        )
        assertEquals(
            RoundedCornerShape(topStart = 8.dp, topEnd = 8.dp, bottomEnd = 12.dp, bottomStart = 12.dp),
            portableSurfaceCornerShape(8.0, 12.0),
        )
    }
}
