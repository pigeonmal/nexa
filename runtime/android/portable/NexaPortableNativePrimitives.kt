package dev.nexa.runtime.portable

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp

/** Concrete Compose counterparts to the iOS portable native primitives. */
internal object NexaPortableNativePrimitives {
    @Composable
    fun text(
        value: String,
        modifier: Modifier = Modifier,
        style: TextStyle? = null,
        maxLines: Int = Int.MAX_VALUE,
    ) {
        if (style != null) {
            Text(value, modifier = modifier, style = style, maxLines = maxLines)
        } else {
            Text(value, modifier = modifier, maxLines = maxLines)
        }
    }

    @Composable
    fun button(
        title: String,
        modifier: Modifier = Modifier,
        textStyle: TextStyle? = null,
        containerColor: Color? = null,
        shape: Shape? = null,
        outlined: Boolean = false,
        contentPadding: PaddingValues = ButtonDefaults.ContentPadding,
        action: () -> Unit,
    ) {
        val colors = if (containerColor != null) {
            ButtonDefaults.buttonColors(containerColor = containerColor)
        } else {
            ButtonDefaults.buttonColors()
        }
        if (outlined) {
            OutlinedButton(
                onClick = action,
                modifier = modifier,
                shape = shape ?: ButtonDefaults.shape,
                colors = if (containerColor != null) {
                    ButtonDefaults.outlinedButtonColors(contentColor = containerColor)
                } else {
                    ButtonDefaults.outlinedButtonColors()
                },
                contentPadding = contentPadding,
                content = { Text(title, style = textStyle ?: TextStyle.Default) },
            )
        } else {
            Button(
                onClick = action,
                modifier = modifier,
                shape = shape ?: ButtonDefaults.shape,
                colors = colors,
                contentPadding = contentPadding,
                content = { Text(title, style = textStyle ?: TextStyle.Default) },
            )
        }
    }

    @Composable
    fun column(
        spacing: Float,
        modifier: Modifier = Modifier,
        horizontalAlignment: Alignment.Horizontal = Alignment.Start,
        verticalArrangementAlignment: Alignment.Vertical? = null,
        content: @Composable () -> Unit,
    ) {
        val columnContent: @Composable ColumnScope.() -> Unit = { content() }
        Column(
            modifier = modifier,
            verticalArrangement = if (verticalArrangementAlignment != null) {
                Arrangement.spacedBy(spacing.dp, verticalArrangementAlignment)
            } else {
                Arrangement.spacedBy(spacing.dp)
            },
            horizontalAlignment = horizontalAlignment,
            content = columnContent,
        )
    }

    @Composable
    fun row(
        spacing: Float,
        modifier: Modifier = Modifier,
        verticalAlignment: Alignment.Vertical = Alignment.Top,
        horizontalArrangementAlignment: Alignment.Horizontal? = null,
        content: @Composable () -> Unit,
    ) {
        val rowContent: @Composable RowScope.() -> Unit = { content() }
        Row(
            modifier = modifier,
            horizontalArrangement = if (horizontalArrangementAlignment != null) {
                Arrangement.spacedBy(spacing.dp, horizontalArrangementAlignment)
            } else {
                Arrangement.spacedBy(spacing.dp)
            },
            verticalAlignment = verticalAlignment,
            content = rowContent,
        )
    }

    @Composable
    fun stack(modifier: Modifier = Modifier, content: @Composable () -> Unit) {
        Box(modifier = modifier, content = { content() })
    }
}
