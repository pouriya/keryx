package io.github.pouriya.keryx

import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.TextUnit

private val persianScript = Regex("[\u0600-\u06FF\u0750-\u077F\u08A0-\u08FF\uFB50-\uFDFF\uFE70-\uFEFF]+")

internal fun AnnotatedString.withPersianFont(): AnnotatedString =
    buildAnnotatedString {
        append(this@withPersianFont)
        for (match in persianScript.findAll(text)) {
            addStyle(SpanStyle(fontFamily = keryxVazir), match.range.first, match.range.last + 1)
        }
    }

internal fun paragraphDirection(
    text: String,
    runs: List<MessageRun>,
): Char {
    var index = 0
    var runIndex = 0
    var isolateDepth = 0
    while (index < text.length) {
        val run = runs.getOrNull(runIndex)
        if (run != null && run.start == index) {
            index = run.end
            runIndex++
            continue
        }
        val point = text.codePointAt(index)
        when {
            point in 0x2066..0x2068 -> isolateDepth++
            point == 0x2069 -> isolateDepth = (isolateDepth - 1).coerceAtLeast(0)
            isolateDepth == 0 ->
                when (Character.getDirectionality(point)) {
                    Character.DIRECTIONALITY_LEFT_TO_RIGHT -> return '\u200E'
                    Character.DIRECTIONALITY_RIGHT_TO_LEFT, Character.DIRECTIONALITY_RIGHT_TO_LEFT_ARABIC -> return '\u200F'
                }
        }
        index += Character.charCount(point)
    }
    return '\u200E'
}

/** Preserve the original value and selection while displaying each paragraph and its tokens in reading order. */
internal object BidiInput : VisualTransformation {
    private val paragraphs = Regex("[^\\r\\n]+")

    override fun filter(text: AnnotatedString): TransformedText {
        if (text.isEmpty()) return TransformedText(text, OffsetMapping.Identity)

        val insertions = mutableListOf<Pair<Int, Char>>()
        for (match in paragraphs.findAll(text.text)) {
            val paragraph = match.value
            val start = match.range.first
            val runs = messageRuns(paragraph, emptyMap(), isolateMentions = true)
            if (runs.isEmpty()) continue
            insertions.add(start to paragraphDirection(paragraph, runs))
            for (run in runs) {
                insertions.add(start + run.start to '\u2066')
                insertions.add(start + run.end to '\u2069')
            }
        }

        if (insertions.isEmpty()) return TransformedText(text.withPersianFont(), OffsetMapping.Identity)

        // All offsets count UTF-16 code units, including any supplementary characters.
        val toVisual = IntArray(text.length + 1)
        val toOriginal = IntArray(text.length + insertions.size + 1)
        var added = 0
        for (offset in 0..text.length) {
            while (insertions.getOrNull(added)?.first == offset) {
                toOriginal[offset + added] = offset
                added++
            }
            toVisual[offset] = offset + added
            toOriginal[toVisual[offset]] = offset
        }
        val display =
            buildAnnotatedString {
                var from = 0
                for ((offset, marker) in insertions) {
                    append(text.subSequence(from, offset))
                    append(marker)
                    from = offset
                }
                append(text.subSequence(from, text.length))
            }.withPersianFont()

        return TransformedText(
            display,
            object : OffsetMapping {
                override fun originalToTransformed(offset: Int) = toVisual[offset]

                override fun transformedToOriginal(offset: Int) = toOriginal[offset]
            },
        )
    }
}

@Composable
internal fun bidiName(name: String): AnnotatedString = bidiName(AnnotatedString(name))

@Composable
internal fun bidiName(name: AnnotatedString): AnnotatedString = remember(name) { BidiInput.filter(name).text }

/** Keep a name together when it appears inside a localized sentence. */
internal fun String.isolateName(): String = "\u2068$this\u2069"

/** A name takes its reading order from its text. Its row still follows the interface direction. */
@Composable
internal fun BidiLabel(
    text: AnnotatedString,
    modifier: Modifier = Modifier,
    color: Color = Color.Unspecified,
    fontSize: TextUnit = TextUnit.Unspecified,
    fontWeight: FontWeight? = null,
    fontFamily: FontFamily? = null,
    letterSpacing: TextUnit = TextUnit.Unspecified,
    lineHeight: TextUnit = TextUnit.Unspecified,
    textAlign: TextAlign? = null,
    overflow: TextOverflow = TextOverflow.Clip,
    softWrap: Boolean = true,
    maxLines: Int = Int.MAX_VALUE,
    style: TextStyle = LocalTextStyle.current,
) {
    val rowStart = if (LocalLayoutDirection.current == LayoutDirection.Rtl) TextAlign.Right else TextAlign.Left
    Text(
        text = text,
        modifier = modifier,
        color = color,
        fontSize = fontSize,
        fontWeight = fontWeight,
        fontFamily = fontFamily,
        letterSpacing = letterSpacing,
        lineHeight = lineHeight,
        textAlign = if (textAlign == null || textAlign == TextAlign.Start) rowStart else textAlign,
        overflow = overflow,
        softWrap = softWrap,
        maxLines = maxLines,
        style = style.copy(textDirection = TextDirection.Content),
    )
}
