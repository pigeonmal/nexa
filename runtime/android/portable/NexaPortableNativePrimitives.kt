package dev.nexa.runtime.portable

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Box
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.unit.dp

/** Concrete Compose counterparts to the iOS portable native primitives. */
internal object NexaPortableNativePrimitives {
    @Composable
    fun text(value: String) {
        Text(value)
    }

    @Composable
    fun button(title: String, action: () -> Unit) {
        Button(onClick = action) { Text(title) }
    }

    @Composable
    fun column(spacing: Float, content: @Composable () -> Unit) {
        Column(verticalArrangement = Arrangement.spacedBy(spacing.dp), content = { content() })
    }

    @Composable
    fun row(spacing: Float, content: @Composable () -> Unit) {
        Row(horizontalArrangement = Arrangement.spacedBy(spacing.dp), content = { content() })
    }

    @Composable
    fun stack(content: @Composable () -> Unit) {
        Box(content = { content() })
    }
}
