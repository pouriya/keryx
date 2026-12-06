// The local introduction shown before account setup.

package io.github.pouriya.keryx

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.exclude
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.PagerState
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.layout.layoutId
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.ExperimentalTextApi
import androidx.compose.ui.text.PlatformTextStyle
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontVariation
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.LineBreak
import androidx.compose.ui.text.style.ResolvedTextDirection
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import kotlinx.coroutines.launch
import kotlin.math.ceil
import kotlin.math.roundToInt

private val onAccent = Color.White

@OptIn(ExperimentalTextApi::class)
private val welcomeVazir =
    FontFamily(
        listOf(400, 500, 550, 600, 650, 700).map { weight ->
            Font(
                R.font.welcome_vazir,
                FontWeight(weight),
                variationSettings = FontVariation.Settings(FontVariation.weight(weight)),
            )
        },
    )

private const val WELCOME_PAGES = 3
private const val WELCOME_CHAT_SCALE = 0.63f
private const val CAPTION_LINE_HEIGHT = 1.55f
private const val VAULT_SLOT_FRACTION = 0.66f
private const val WING_SLOT_FRACTION = VAULT_SLOT_FRACTION * 1.20f

// The HTML was measured on the reference phone at 0.9 font scale. Keep Android's
// font scale active, while making those measurements agree at the reference setting.
private fun welcomeSp(pixels: Float) = (pixels / 0.9f).sp

@Composable
internal fun Welcome(
    language: String,
    onLanguage: (String) -> Unit,
    page: Int,
    onPage: (Int) -> Unit,
    onTheme: (Boolean) -> Unit,
    onConnect: () -> Unit,
) {
    val dark = isDark()
    val ink = ink()
    val persian = language == "fa"
    val pager = rememberPagerState(page) { WELCOME_PAGES }
    val scope = rememberCoroutineScope()
    val navigate: (Int) -> Unit = { index -> scope.launch { pager.animateScrollToPage(index) } }
    LaunchedEffect(pager) {
        snapshotFlow { pager.settledPage }.collect(onPage)
    }
    Bars(ink.page, dark)
    CompositionLocalProvider(
        LocalTextStyle provides
            TextStyle(
                fontFamily = if (persian) welcomeVazir else FontFamily.SansSerif,
                letterSpacing = 0.sp,
                platformStyle = PlatformTextStyle(includeFontPadding = false),
            ),
    ) {
        Column(Modifier.fillMaxSize().background(ink.page)) {
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .windowInsetsPadding(WindowInsets.safeDrawing.exclude(WindowInsets.navigationBars))
                        .padding(start = 26.dp, end = 26.dp, top = 8.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    val linkColor = actionLinkColor()
                    WelcomeToggle(
                        stringResource(if (dark) R.string.theme_light else R.string.theme_dark),
                        linkColor,
                        fontFamily = if (persian) welcomeVazir else FontFamily.SansSerif,
                    ) { onTheme(!dark) }
                    WelcomeToggle(if (persian) "EN" else "FA", linkColor) { onLanguage(if (persian) "en" else "fa") }
                }
            }
            HorizontalPager(pager, Modifier.weight(1f).fillMaxWidth()) { index ->
                BoxWithConstraints(Modifier.fillMaxSize()) {
                    val frameWidth = maxWidth
                    val artworkHeight = maxHeight - 8.dp
                    val availableWidth = maxWidth - 32.dp
                    val artworkSize =
                        if (index == 0) {
                            minOf(artworkHeight * 0.68f, availableWidth / 0.86f)
                        } else {
                            minOf(artworkHeight * 0.60f, availableWidth)
                        }.coerceAtLeast(0.dp)
                    val captionReserve =
                        with(LocalDensity.current) { welcomeSp(agentCaptionSize(frameWidth) * CAPTION_LINE_HEIGHT).toDp() * 3 }
                    val gutter =
                        if (index == 1) {
                            24.dp
                        } else if (frameWidth <= 320.dp) {
                            12.dp
                        } else {
                            16.dp
                        }
                    WelcomePane(
                        gutter,
                        artworkFraction =
                            when (index) {
                                0 -> WING_SLOT_FRACTION
                                1 -> VAULT_SLOT_FRACTION
                                else -> null
                            },
                        captionReserve = captionReserve,
                        media = {
                            when (index) {
                                0 ->
                                    WelcomeIllustration(
                                        if (dark) whiteWing else navyWing,
                                        artworkSize,
                                    )
                                1 -> WelcomeIllustration(vault, artworkSize)
                                else -> WelcomeChatPreview(ink, dark, persian) { navigate(1) }
                            }
                        },
                    ) {
                        when (index) {
                            0 -> WelcomeOpeningCopy(ink, frameWidth, persian)
                            1 -> WelcomeEncryptionCopy(ink, frameWidth)
                            else -> WelcomeAgentCaption(ink, frameWidth)
                        }
                    }
                }
            }
            WelcomePosition(pager, dark, navigate)
            Box(
                Modifier
                    .fillMaxWidth()
                    .windowInsetsPadding(WindowInsets.navigationBars)
                    .padding(start = 24.dp, end = 24.dp, bottom = 28.dp)
                    .height(52.dp)
                    .clip(RoundedCornerShape(14.dp))
                    .background(buttonBlue)
                    .clickable(role = Role.Button, onClick = onConnect),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    stringResource(R.string.welcome_connect),
                    color = onAccent,
                    fontSize = welcomeSp(14.4f),
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = welcomeSp(0.32f),
                )
            }
        }
    }
}

@Composable
private fun WelcomePane(
    gutter: Dp,
    artworkFraction: Float?,
    captionReserve: Dp,
    media: @Composable () -> Unit,
    copy: @Composable () -> Unit,
) {
    Layout(
        modifier = Modifier.fillMaxSize(),
        content = {
            Box { media() }
            Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) { copy() }
        },
    ) { measurables, constraints ->
        val insetWidth = (constraints.maxWidth - 2 * gutter.roundToPx()).coerceAtLeast(0)
        val caption = measurables[1].measure(Constraints(maxWidth = insetWidth))
        val contentHeight = (constraints.maxHeight - 8.dp.roundToPx()).coerceAtLeast(0)
        val artworkHeight =
            artworkFraction?.let { (contentHeight * it).roundToInt() }
                ?: (contentHeight - minOf(captionReserve.roundToPx(), (contentHeight * 0.35f).roundToInt()))
        val artworkWidth = if (artworkFraction != null) constraints.maxWidth else insetWidth
        val previewInset = if (artworkFraction == null) minOf(12.dp.roundToPx(), (artworkHeight * 0.08f).roundToInt()) else 0
        val art = measurables[0].measure(Constraints(maxWidth = artworkWidth, maxHeight = artworkHeight - 2 * previewInset))
        val artTop = (artworkHeight - art.height) / 2
        val artBottom = artTop + art.height
        val copyGap = constraints.maxHeight - artBottom
        val copyLimit = copyGap - minOf(8.dp.toPx(), copyGap * 0.2f)
        val scale = (copyLimit / caption.height.coerceAtLeast(1)).coerceAtMost(1f)
        val captionTop = artBottom + ((copyGap - caption.height * scale) / 2f).roundToInt()
        layout(constraints.maxWidth, constraints.maxHeight) {
            art.place((constraints.maxWidth - art.width) / 2, artTop)
            caption.placeWithLayer(((constraints.maxWidth - caption.width * scale) / 2f).roundToInt(), captionTop) {
                scaleX = scale
                scaleY = scale
                transformOrigin = TransformOrigin(0f, 0f)
            }
        }
    }
}

// Align the visible illustrations using their alpha bounds, including the padding in the source PNGs.
private data class WelcomeArt(
    val resource: Int,
    val pixels: Int,
    val centerX: Float,
    val centerY: Float,
    val visibleWidth: Int,
    val visibleHeight: Int,
)

private val navyWing = WelcomeArt(R.drawable.keryx_wing_navy, 1024, 506f, 518.5f, 718, 851)
private val whiteWing = WelcomeArt(R.drawable.keryx_wing_white, 1024, 508f, 502.5f, 738, 867)
private val vault = WelcomeArt(R.drawable.welcome_quantum_vault, 456, 225f, 235f, 298, 310)

@Composable
private fun WelcomeIllustration(
    art: WelcomeArt,
    size: Dp,
) {
    Layout(
        modifier = Modifier.height(size),
        content = { Image(painterResource(art.resource), null) },
    ) { measurables, constraints ->
        val sourceScale = minOf(constraints.maxHeight.toFloat() / art.visibleHeight, constraints.maxWidth.toFloat() / art.visibleWidth)
        val width = (art.visibleWidth * sourceScale).roundToInt()
        val imageSize = (art.pixels * sourceScale).roundToInt()
        val image = measurables.single().measure(Constraints.fixed(imageSize, imageSize))
        layout(width, constraints.maxHeight) {
            image.place(
                (width / 2f - art.centerX * sourceScale).roundToInt(),
                (constraints.maxHeight / 2f - art.centerY * sourceScale).roundToInt(),
            )
        }
    }
}

@Composable
private fun WelcomeToggle(
    label: String,
    text: Color,
    fontFamily: FontFamily = FontFamily.SansSerif,
    onClick: () -> Unit,
) {
    Box(
        Modifier
            .height(44.dp)
            .widthIn(min = 44.dp)
            .clickable(interactionSource = null, indication = null, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            Modifier.padding(horizontal = 8.dp),
            color = text,
            fontFamily = fontFamily,
            fontSize = welcomeSp(11.7f),
            fontWeight = FontWeight.SemiBold,
        )
    }
}

private fun welcomeDot(dark: Boolean) = Color(if (dark) 0xFF5E6A78 else 0xFFC5D4E8)

@Composable
private fun WelcomePosition(
    pager: PagerState,
    dark: Boolean,
    navigate: (Int) -> Unit,
) {
    Box(Modifier.fillMaxWidth().height(32.dp), contentAlignment = Alignment.TopCenter) {
        Row {
            repeat(WELCOME_PAGES) { index ->
                val label = stringResource(R.string.welcome_page, index + 1, WELCOME_PAGES)
                Box(
                    Modifier
                        .size(width = 28.dp, height = 32.dp)
                        .semantics {
                            contentDescription = label
                            selected = index == pager.settledPage
                        }.clickable(role = Role.Tab) { navigate(index) },
                    contentAlignment = Alignment.TopCenter,
                ) {
                    Box(Modifier.padding(top = 4.dp).size(6.dp).background(welcomeDot(dark), CircleShape))
                }
            }
        }
        Canvas(Modifier.matchParentSize()) {
            val position = (pager.currentPage + pager.currentPageOffsetFraction).coerceIn(0f, (WELCOME_PAGES - 1).toFloat())
            val direction = if (layoutDirection == LayoutDirection.Rtl) -1 else 1
            val x = center.x + (position - (WELCOME_PAGES - 1) / 2f) * 28.dp.roundToPx() * direction
            drawRoundRect(
                color = buttonBlue,
                topLeft = Offset(x - 9.dp.toPx(), 4.dp.roundToPx().toFloat()),
                size = Size(18.dp.toPx(), 6.dp.toPx()),
                cornerRadius = CornerRadius(3.dp.toPx()),
            )
        }
    }
}

@Composable
private fun WelcomeOpeningCopy(
    ink: Ink,
    frameWidth: Dp,
    persian: Boolean,
) {
    WelcomeCopy(
        stringResource(R.string.welcome_name),
        29f,
        ink.text,
        weight = FontWeight(650),
        line = 37.7f,
    )
    BoxWithConstraints(Modifier.fillMaxWidth().padding(top = 8.dp), contentAlignment = Alignment.Center) {
        val slogan = stringResource(R.string.welcome_line)
        val size = (frameWidth.value * 0.048f).coerceIn(14f, 17f)
        val style = LocalTextStyle.current.copy(fontSize = welcomeSp(size))
        val measured = rememberTextMeasurer().measure(slogan, style = style, softWrap = false, maxLines = 1).size.width
        val available = with(LocalDensity.current) { maxWidth.roundToPx() }
        val fit = if (measured > available) size * available / measured else size
        Text(
            slogan,
            color = ink.muted,
            fontSize = welcomeSp(fit),
            lineHeight = welcomeSp(fit * if (persian) 1.55f else 1.45f),
            textAlign = TextAlign.Center,
            softWrap = false,
            maxLines = 1,
        )
    }
}

@Composable
private fun WelcomeEncryptionCopy(
    ink: Ink,
    frameWidth: Dp,
) {
    Column(Modifier.widthIn(max = 336.dp).fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        val titleSize = (frameWidth.value * 0.068f).coerceIn(22f, 26f)
        WelcomeCopy(
            stringResource(R.string.welcome_encryption_title),
            titleSize,
            ink.text,
            weight = FontWeight(650),
            line = titleSize * 1.2f,
        )
        WelcomeCopy(
            stringResource(R.string.welcome_encryption_body),
            15f,
            ink.muted,
            Modifier.padding(top = 12.dp),
            lineBreak = LineBreak.Simple,
        )
        WelcomeCopy(
            stringResource(R.string.welcome_open_source),
            15f,
            ink.text,
            Modifier.padding(top = 10.dp),
            FontWeight.Medium,
        )
    }
}

@Composable
private fun WelcomeCopy(
    text: String,
    size: Float,
    color: Color,
    modifier: Modifier = Modifier,
    weight: FontWeight = FontWeight.Normal,
    line: Float = size * 1.55f,
    lineBreak: LineBreak = LineBreak.Heading,
) {
    Text(
        text,
        modifier,
        color = color,
        fontSize = welcomeSp(size),
        lineHeight = welcomeSp(line),
        textAlign = TextAlign.Center,
        fontWeight = weight,
        style = LocalTextStyle.current.copy(lineBreak = lineBreak),
    )
}

@Composable
private fun WelcomeChatPreview(
    ink: Ink,
    dark: Boolean,
    persian: Boolean,
    back: () -> Unit,
) {
    val density = Density(LocalDensity.current.density, fontScale = 0.9f)
    Layout(
        content = {
            CompositionLocalProvider(LocalDensity provides density) {
                WelcomeChat(ink, 384.dp, dark, persian, back)
            }
        },
    ) { measurables, constraints ->
        val width = 384.dp.roundToPx()
        val height = 700.dp.roundToPx()
        val chat = measurables.single().measure(Constraints.fixed(width, height))
        val scale = minOf(WELCOME_CHAT_SCALE, constraints.maxWidth.toFloat() / width, constraints.maxHeight.toFloat() / height)
        layout((chat.width * scale).roundToInt(), (chat.height * scale).roundToInt()) {
            chat.placeWithLayer(0, 0) {
                scaleX = scale
                scaleY = scale
                transformOrigin = TransformOrigin(0f, 0f)
            }
        }
    }
}

private fun agentCaptionSize(frameWidth: Dp) = (frameWidth.value * 0.048f).coerceIn(14f, 17f)

@Composable
private fun WelcomeAgentCaption(
    ink: Ink,
    frameWidth: Dp,
) {
    val size = agentCaptionSize(frameWidth)
    val intro = stringResource(R.string.welcome_chat_intro)
    val termColor = actionLinkColor()
    val styledIntro =
        remember(intro, termColor) {
            val terms = Regex("\\b(Agent|Skill|agents|skills)\\b")
            buildAnnotatedString {
                append(intro)
                for (term in terms.findAll(intro)) {
                    addStyle(
                        SpanStyle(color = termColor, fontFamily = FontFamily.SansSerif, fontWeight = FontWeight.Bold),
                        term.range.first,
                        term.range.last + 1,
                    )
                }
            }
        }
    Text(
        styledIntro,
        Modifier.widthIn(max = 336.dp),
        color = ink.muted,
        fontSize = welcomeSp(size),
        lineHeight = welcomeSp(size * CAPTION_LINE_HEIGHT),
        textAlign = TextAlign.Center,
        fontWeight = FontWeight.Normal,
        style = LocalTextStyle.current.copy(lineBreak = LineBreak.Heading),
    )
}

@Composable
private fun WelcomeChat(
    ink: Ink,
    frameWidth: Dp,
    dark: Boolean,
    persian: Boolean,
    back: () -> Unit,
) {
    val day = Color(if (dark) 0xFF1E2833 else 0xFFF1F3F6)
    val canvas = Color(if (dark) 0xFF10161D else 0xFFEEEFF2)
    val shape = RoundedCornerShape(12.dp)
    val narrow = frameWidth <= 320.dp
    val bodySize = (frameWidth.value * 0.038f).coerceIn(12.5f, 13.5f)
    val textDirection = LocalLayoutDirection.current
    Box(Modifier.clip(shape).background(ink.page)) {
        Column(Modifier.fillMaxSize()) {
            WelcomeChatHeader(ink, narrow, back)
            CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
                Column(
                    Modifier.weight(1f).fillMaxWidth().background(canvas).padding(horizontal = 10.dp, vertical = 7.dp),
                    verticalArrangement = Arrangement.spacedBy(if (narrow) 4.dp else 5.dp),
                ) {
                    Text(
                        stringResource(R.string.chat_today),
                        Modifier
                            .align(Alignment.CenterHorizontally)
                            .clip(RoundedCornerShape(10.dp))
                            .background(day)
                            .padding(horizontal = 10.dp, vertical = 3.dp),
                        color = ink.muted,
                        fontSize = welcomeSp(12f),
                        lineHeight = welcomeSp(16.2f),
                        fontWeight = FontWeight.SemiBold,
                    )
                    WelcomeChatBubble(
                        ink,
                        frameWidth,
                        dark,
                        textDirection,
                        "10:00",
                        sent = true,
                    ) { last ->
                        WelcomeChatText(stringResource(R.string.welcome_chat_request), ink.text, bodySize, last)
                    }
                    WelcomeChatBubble(
                        ink,
                        frameWidth,
                        dark,
                        textDirection,
                        "10:00",
                        footer = { WelcomeActivityFooter(ink, dark, persian) },
                    ) { _ ->
                        val tone = Color(if (dark) 0xFFC5D4E8 else 0xFF315E9C)
                        Row(horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                            Box(Modifier.padding(top = 2.dp)) { Glyph(Glyphs.bolt, tone, 16.dp, 1.8f) }
                            WelcomeChatText(stringResource(R.string.welcome_chat_activity), ink.text, bodySize)
                        }
                    }
                    WelcomeChatBubble(
                        ink,
                        frameWidth,
                        dark,
                        textDirection,
                        "10:01",
                        Modifier.width(minOf(if (narrow) 200.dp else 228.dp, frameWidth * 0.78f)),
                    ) { _ ->
                        WelcomeChart(ink, dark, persian)
                    }
                    WelcomeChatBubble(
                        ink,
                        frameWidth,
                        dark,
                        textDirection,
                        "10:02",
                        sent = true,
                    ) { last ->
                        WelcomeChatText(stringResource(R.string.welcome_chat_reminder_request), ink.text, bodySize, last)
                    }
                    WelcomeChatBubble(
                        ink,
                        frameWidth,
                        dark,
                        textDirection,
                        "10:02",
                    ) { last ->
                        WelcomeChatText(stringResource(R.string.welcome_chat_reminder_confirm), ink.text, bodySize, last)
                    }
                    WelcomeChatBubble(
                        ink,
                        frameWidth,
                        dark,
                        textDirection,
                        "13:02",
                    ) { last ->
                        WelcomeChatText(stringResource(R.string.welcome_chat_reminder), ink.text, bodySize, last)
                    }
                }
            }
            WelcomeChatComposer(ink)
        }
        Box(Modifier.matchParentSize().border(1.dp, welcomeDot(dark), shape))
    }
}

@Composable
private fun WelcomeChatHeader(
    ink: Ink,
    narrow: Boolean,
    back: () -> Unit,
) {
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    val name = stringResource(R.string.welcome_chat_agent)
    Row(
        Modifier.fillMaxWidth().height(if (narrow) 56.dp else 58.dp).padding(start = 4.dp, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(stringResource(R.string.back), back, 48.dp) { BackMark(ink.text, rtl) }
        Box(Modifier.padding(start = 2.dp, end = 10.dp).size(44.dp)) {
            Image(
                painterResource(R.drawable.welcome_sales_agent),
                null,
                Modifier.fillMaxSize().clip(CircleShape),
                contentScale = ContentScale.Crop,
            )
            AgentBadge(Modifier.align(Alignment.BottomStart), 13.dp, ink.page)
            PresenceDot("online", 7.dp, 2.dp, ink.page, Modifier.align(Alignment.BottomEnd))
        }
        Column {
            Text(name, color = ink.text, fontSize = welcomeSp(17f), lineHeight = welcomeSp(23f), fontWeight = FontWeight.Bold)
            Text(
                stringResource(R.string.presence_online),
                color = Color(0xFF2EAD5B),
                fontSize = welcomeSp(13f),
                lineHeight = welcomeSp(17.5f),
            )
        }
    }
}

@Composable
private fun WelcomeChatBubble(
    ink: Ink,
    frameWidth: Dp,
    dark: Boolean,
    direction: LayoutDirection,
    time: String,
    modifier: Modifier = Modifier,
    sent: Boolean = false,
    footer: (@Composable () -> Unit)? = null,
    body: @Composable (LastLine) -> Unit,
) {
    val last = remember { LastLine() }
    val shape = RoundedCornerShape(16.dp)
    // The sample's sender sides are physical. Individual bubbles still read in the selected language.
    BoxWithConstraints(
        Modifier.fillMaxWidth(),
        contentAlignment = if (sent) Alignment.CenterEnd else Alignment.CenterStart,
    ) {
        val limit = minOf(frameWidth * 0.78f, maxWidth * 0.88f)
        CompositionLocalProvider(LocalLayoutDirection provides direction) {
            Layout(
                modifier =
                    modifier
                        .widthIn(max = limit)
                        .clip(shape)
                        .background(if (sent) sentMessageFill(dark) else incomingMessageFill(dark))
                        .then(if (!dark && !sent) Modifier.border(1.dp, lightIncomingMessageLine, shape) else Modifier)
                        .padding(horizontal = 10.dp)
                        .padding(top = 6.dp, bottom = 5.dp),
                measurePolicy = floatTime(last, 10.dp, 5.dp),
                content = {
                    Box(Modifier.layoutId(TEXT_ID)) { body(last) }
                    Row(
                        Modifier.layoutId(TIME_ID),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                    ) {
                        val tone = if (sent) sentMessageQuiet(dark) else ink.muted
                        val display =
                            if (direction == LayoutDirection.Rtl) {
                                time.map { digit -> if (digit in '0'..'9') '۰' + (digit - '0') else digit }.joinToString("")
                            } else {
                                time
                            }
                        Text(
                            display,
                            color = tone,
                            fontSize = welcomeSp(11f),
                            lineHeight = welcomeSp(14.85f),
                            fontWeight = FontWeight.Medium,
                            style = LocalTextStyle.current.copy(textDirection = TextDirection.Ltr),
                        )
                        if (sent) Checks(Color(if (dark) 0xFF6CB0FF else 0xFF315E9C), two = true)
                    }
                    if (footer != null) Box(Modifier.layoutId(FOOT_ID)) { footer() }
                },
            )
        }
    }
}

@Composable
private fun WelcomeChatText(
    text: String,
    color: Color,
    size: Float,
    last: LastLine? = null,
) {
    val rtl = LocalLayoutDirection.current == LayoutDirection.Rtl
    Text(
        text,
        color = color,
        fontSize = welcomeSp(size),
        lineHeight = welcomeSp(size * 1.35f),
        style = LocalTextStyle.current.copy(textDirection = TextDirection.Content),
        onTextLayout = { result ->
            if (last != null) {
                val end = result.lineCount - 1
                val direction = result.getParagraphDirection(result.getLineStart(end))
                val along = (direction == ResolvedTextDirection.Rtl) == rtl
                last.width = if (along) ceil(result.getLineRight(end) - result.getLineLeft(end)).toInt() else null
            }
        },
    )
}

@Composable
private fun WelcomeActivityFooter(
    ink: Ink,
    dark: Boolean,
    persian: Boolean,
) {
    val text = if (dark) buttonBlue else Color(0xFF315E9C)
    Column {
        Spacer(Modifier.fillMaxWidth().height(1.dp).background(ink.line))
        Row(
            Modifier.fillMaxWidth().height(29.dp).padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            Text(
                stringResource(R.string.activity_count, if (persian) "۲" else "2"),
                color = text,
                fontSize = welcomeSp(13f),
                fontWeight = FontWeight.Bold,
            )
            Glyph(GroupGlyphs.down, text, 16.dp, 1.5f)
        }
    }
}

@Composable
private fun WelcomeChart(
    ink: Ink,
    dark: Boolean,
    persian: Boolean,
) {
    val graphic =
        when {
            persian && dark -> R.drawable.welcome_sales_fa_dark
            persian -> R.drawable.welcome_sales_fa_light
            dark -> R.drawable.welcome_sales_en_dark
            else -> R.drawable.welcome_sales_en_light
        }
    Column {
        Text(
            stringResource(R.string.welcome_chat_chart_title),
            Modifier.padding(bottom = 6.dp),
            color = ink.text,
            fontSize = welcomeSp(15f),
            lineHeight = welcomeSp(20.25f),
            fontWeight = FontWeight.Bold,
        )
        Image(
            painterResource(graphic),
            stringResource(R.string.welcome_chat_chart_description),
            Modifier.fillMaxWidth().aspectRatio(1.5f).clip(RoundedCornerShape(9.dp)),
        )
    }
}

@Composable
private fun WelcomeChatComposer(ink: Ink) {
    val shape = RoundedCornerShape(26.dp)
    Row(
        Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = 6.dp, bottom = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Box(Modifier.size(44.dp), contentAlignment = Alignment.Center) {
            Glyph(AttachmentGlyphs.clip, ink.muted, 21.dp, 1.8f)
        }
        Row(
            Modifier
                .weight(1f)
                .height(48.dp)
                .clip(shape)
                .background(ink.field)
                .border(1.dp, ink.line, shape)
                .padding(start = 11.dp, end = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            SmileMark(ink.muted)
            Text(
                stringResource(R.string.chat_message_hint),
                Modifier.weight(1f),
                color = ink.muted,
                fontSize = welcomeSp(16f),
                maxLines = 1,
            )
            Box(Modifier.size(44.dp).clip(CircleShape).background(buttonBlue), contentAlignment = Alignment.Center) {
                Glyph(AttachmentGlyphs.mic, onAccent, 21.dp, 1.8f)
            }
        }
    }
}

internal fun activity(context: Context): Activity {
    var current = context
    while (current is ContextWrapper) {
        if (current is Activity) {
            return current
        }
        current = current.baseContext
    }
    error("Welcome has no activity")
}

/** The page colour behind the status and navigation bars, put back when this screen goes. */
@Composable
@Suppress("DEPRECATION")
internal fun Bars(
    page: Color,
    dark: Boolean,
) {
    val view = LocalView.current
    DisposableEffect(page, dark) {
        val window = activity(view.context).window
        val status = window.statusBarColor
        val navigation = window.navigationBarColor
        val bars = WindowCompat.getInsetsController(window, view)
        val lightStatus = bars.isAppearanceLightStatusBars
        val lightNavigation = bars.isAppearanceLightNavigationBars
        val colour = page.toArgb()
        window.statusBarColor = colour
        window.navigationBarColor = colour
        // The page draws behind the three buttons, so their inset can lift the button clear of them.
        WindowCompat.setDecorFitsSystemWindows(window, false)
        bars.isAppearanceLightStatusBars = !dark
        bars.isAppearanceLightNavigationBars = !dark
        ViewCompat.requestApplyInsets(view)
        onDispose {
            WindowCompat.setDecorFitsSystemWindows(window, true)
            ViewCompat.requestApplyInsets(view)
            window.statusBarColor = status
            window.navigationBarColor = navigation
            bars.isAppearanceLightStatusBars = lightStatus
            bars.isAppearanceLightNavigationBars = lightNavigation
        }
    }
}
