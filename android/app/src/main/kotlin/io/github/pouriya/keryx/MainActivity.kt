// The bare screen: a few plain fields and buttons, the chats, the open chat's messages, and a list
// of what happened, enough to log in, send an encrypted message or files and make a call. The account
// screens replace it. What happened shows each event's type only, never words, passwords, tokens
// or message text. A file shows as a row that downloads it and opens it in another app. A ringing call shows as a card, and a joined call takes the whole screen.

package io.github.pouriya.keryx

import android.Manifest
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.Bitmap
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.ProvideTextStyle
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.content.FileProvider
import androidx.emoji2.bundled.BundledEmojiCompatConfig
import androidx.emoji2.text.EmojiCompat
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import java.nio.ByteBuffer
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap

class MainActivity : ComponentActivity() {
    private lateinit var vault: Vault
    private val language = mutableStateOf("en")

    /** Welcome, then account setup, then words, then the chat list. The test screen stays in the code. */
    private enum class Place { Welcome, Setup, Words, Chats, Test }

    private enum class After { None, EnterSignUp, LogIn, SignUp, SetupLink }

    private val place = mutableStateOf(Place.Welcome)
    private val welcomePage = mutableStateOf(0)
    private val welcomeDark = mutableStateOf<Boolean?>(null)
    private val server = mutableStateOf("http://127.0.0.1:5991")
    private val serverFine = mutableStateOf<Boolean?>(null)
    private val address = mutableStateOf("")
    private val username = mutableStateOf("")
    private val password = mutableStateOf("")
    private val signingUp = mutableStateOf(false)
    private val addressError = mutableStateOf<Int?>(null)
    private val checking = mutableStateOf(false)
    private val reached = mutableStateOf(false)
    private val gapField = mutableStateOf("")
    private val focusNonce = mutableStateOf(0)
    private val linkError = mutableStateOf<Int?>(null)
    private val formError = mutableStateOf<String?>(null)
    private val signInNotice = mutableStateOf<LoginReason?>(null)
    private var nextAccountTag = 1L
    private var accountTag: Long? = null
    private var captchaTag: Long? = null
    private val registration = mutableStateOf<Boolean?>(null)
    private val captchaOn = mutableStateOf(false)
    private val captchaId = mutableStateOf<String?>(null)
    private val captchaImage = mutableStateOf<String?>(null)
    private val captchaAnswer = mutableStateOf("")
    private val busy = mutableStateOf(false)
    private val linkStage = mutableStateOf(false)
    private val setupPaste = mutableStateOf("")
    private val setupToken = mutableStateOf<String?>(null)
    private var linkBase: String? = null
    private var checkedAddress: String? = null
    private var pendingAddress: String? = null
    private var checkGeneration = 0
    private var afterCheck = After.None
    private val words = mutableStateOf<String?>(null)
    private val wordsRestore = mutableStateOf(false)
    private val wordsError = mutableStateOf<String?>(null)
    private var wordsBack: () -> Boolean = { false }
    private val chats = mutableStateListOf<ChatItem>()
    private val list = ChatRows()
    private val folders = FolderState({ engine.submit(it) }, { engine.localId() })
    private val people = mutableStateMapOf<String, AccountBrief>()
    private val me = mutableStateOf<String?>(null)

    /** The open account's settings from `kv`, opened, with a copy kept in its folder for a start offline. */
    private val settings = mutableStateMapOf<String, JsonElement>()

    /** A language from `kv` that waits for the call to end, so another device never changes a call's screen. */
    private var pendingLanguage: String? = null

    /** Set while a new account sets up its words, so its first language is the welcome screen's. */
    private var freshAccount = false

    /** True for a moment as each connection try starts, so Connecting… drops its dots and shows a retry. */
    private val trying = mutableStateOf(false)
    private var blinkGen = 0
    private val serverName = mutableStateOf<String?>(null)
    private val linkState = mutableStateOf(Link.Connecting)
    private val unreadCounts = mutableStateMapOf<String, Int>()
    private val found = mutableStateListOf<AccountBrief>()
    private val foundFor = mutableStateOf("")
    private var directoryRequest: String? = null
    private var latestSearch = ""

    /** New-device notices seen so far, by chat and seq, shown again once their device's name is known. */
    private val notices = LinkedHashMap<Pair<String, Long>, Event.Notice>()

    /** This account's devices by id, as "Android 15", for the notices. */
    private val deviceNames = HashMap<String, String>()
    private var devicesAsked = false

    /** The message part of the list's search. */
    private val messageSearch = MessageSearch()
    private var scriptSearchPage by mutableStateOf<ScriptNavigation?>(null)
    private val chosen = mutableStateOf<String?>(null)
    private val messages = mutableStateListOf<Shown>()
    private val talk = Talk()
    private val timesAnswer = mutableStateOf<TimesAnswer?>(null)

    /** The server's sticker packs, once asked for; stickers kept on disk; stickers the server no longer has. */
    private val stickerPacks = mutableStateOf<List<StickerPack>?>(null)

    /** Every emoji a reaction can be, by group, asked of core the first time the picker opens. */
    private val emojiGroups = mutableStateOf<List<EmojiGroup>?>(null)
    private val stickersKept = mutableStateMapOf<String, Boolean>()
    private val stickersGone = mutableStateMapOf<String, Boolean>()
    private var loadingOlder = false
    private val happened = mutableStateListOf<String>()

    private data class OwnershipDraft(
        val account: String,
        val chats: List<OwnershipOfferChat>,
        val tag: Long,
        val direct: String? = null,
    )

    private var ownershipDraft: OwnershipDraft? = null
    private var lookingFor: String? = null
    private lateinit var engine: Engine
    private lateinit var platform: Platform
    private val workers = ConcurrentHashMap<Pair<String, String>, Engine>()
    private val savedAccounts = mutableStateListOf<SavedAccount>()
    private val cachedAccountEvents = HashMap<Engine, LinkedHashMap<String, Event>>()
    private val pausedWorkers = HashMap<Engine, LoginReason>()
    private val linkedWorkers = HashSet<Engine>()
    private val accountScreen = mutableStateOf(0)
    private val choosingAccount = mutableStateOf(false)
    private val devicesOpen = mutableStateOf(false)
    private val listedDevices = mutableStateOf<List<DeviceItem>?>(null)
    private val endingDevice = mutableStateOf<DeviceItem?>(null)
    private val queueOpen = mutableStateOf<Engine?>(null)
    private val queuePassword = mutableStateOf<Pair<Engine, String>?>(null)
    private val confirmLogout = mutableStateOf(false)
    private val actionNotice = mutableStateOf<String?>(null)
    private lateinit var profiles: Profiles
    private lateinit var agentAccounts: AgentAccounts

    /** This account's groups and channels, kept from core's events. */
    private val groups = GroupState()
    private lateinit var groupHost: GroupHost

    /** The + menu, the create sheet's chat type, and the group page, invitation or findable chat open over the list. */
    private val newMenu = mutableStateOf(false)
    private val creatingType = mutableStateOf<Int?>(null)
    private val groupOpen = mutableStateOf<Pair<String, GroupSub>?>(null)
    private val invitationOpen = mutableStateOf<String?>(null)
    private val foundOpen = mutableStateOf<FoundChat?>(null)

    /** The thread open as a sheet over the chat, by its first message's seq. */
    private val threadOpen = mutableStateOf<Long?>(null)
    private val topicsSheet = mutableStateOf(false)

    /** A topic's page open over the chat, by chat and topic, General's as empty; and the new-topic page by chat. */
    private val topicPage = mutableStateOf<Pair<String, String>?>(null)
    private val newTopic = mutableStateOf<String?>(null)

    /** Rules shown once this run, so a sheet just closed does not come back before its mark is read. */
    private val rulesSeen = androidx.compose.runtime.mutableStateListOf<String>()

    /** Whose profile is open over the list or the chat, if anyone's. */
    private val profileOf = mutableStateOf<String?>(null)
    private val ownerProfileOf = mutableStateOf<String?>(null)
    private val agentsOpen = mutableStateOf(false)
    private var netUp = true
    private var probeGen = 0
    private var leaving = false
    private var watchingNet = false
    private val connectivity by lazy { getSystemService(ConnectivityManager::class.java) }
    private val netCallback =
        object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                runOnUiThread {
                    val back = !netUp
                    netUp = true
                    if (back) activeWorkers().forEach { it.send(Command.NetworkBack) }
                    if (back && place.value == Place.Chats && linkState.value == Link.Waiting) {
                        linkState.value = Link.Connecting
                        probe()
                    }
                }
            }

            override fun onLost(network: Network) {
                runOnUiThread {
                    netUp = false
                    if (place.value == Place.Chats) {
                        linkState.value = Link.Waiting
                        probeGen++
                    }
                }
            }
        }

    /** The call ringing here, as its start message, until it is answered, declined or ended. */
    private val ringing = mutableStateOf<Shown?>(null)
    private val session = mutableStateOf<CallSession?>(null)

    /** The chat a call was just started in, then its message's local id, until it has a seq. */
    private var starting: String? = null
    private var startingLocal: Long? = null
    private val callPreview = mutableStateOf<CallPreview?>(null)
    private val callDetail = mutableStateOf<Pair<String, Long>?>(null)
    private val callArchive = mutableStateOf<List<ShownCallEvent>?>(null)
    private var playCallOnOpen = false
    private var callDevices = CallDevices()
    private var outgoingCall: String? = null
    private var granted: (() -> Unit)? = null

    private val opening = HashMap<String, FileInfo>()

    /** The chat and caption the picker was opened for. */
    private var picking: Pair<String, String>? = null
    private val picker =
        registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
            val (chat, caption) = picking ?: return@registerForActivityResult
            picking = null
            if (uris.isNotEmpty()) {
                engine.sendFiles(chat, uris, caption)
            }
        }

    private val asking =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
            granted?.invoke()
            granted = null
        }

    /** The resources in the language chosen since this activity started, or none while it is the starting one. */
    private var localized: android.content.res.Resources? = null

    /** Moves each time the language or the screen changes, so the screen reads its resources again. */
    private val shaped = androidx.compose.runtime.mutableIntStateOf(0)

    override fun getResources(): android.content.res.Resources = localized ?: super.getResources()

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (localized != null) localize(language.value)
        shaped.intValue++
    }

    /**
     * Swaps the language in place, chosen by the author over rebuilding the activity, which closed the
     * engine and its connection: strings and layout direction follow, and nothing reconnects.
     */
    private fun localize(code: String) {
        val locale = Locale.forLanguageTag(code)
        val config = Configuration(super.getResources().configuration)
        config.setLocale(locale)
        config.setLayoutDirection(locale)
        localized = createConfigurationContext(config).resources
        language.value = code
        shaped.intValue++
    }

    override fun attachBaseContext(newBase: Context) {
        val code = Vault(newBase).note("lang")?.takeIf { it == "en" || it == "fa" } ?: "en"
        val locale = Locale.forLanguageTag(code)
        val config = Configuration(newBase.resources.configuration)
        config.setLocale(locale)
        config.setLayoutDirection(locale)
        super.attachBaseContext(newBase.createConfigurationContext(config))
    }

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        // The bundled emoji font draws whatever the phone's own font lacks. Started once per process.
        EmojiCompat.init(BundledEmojiCompatConfig(applicationContext))
        vault = Vault(applicationContext)
        language.value = vault.note("lang")?.takeIf { it == "en" || it == "fa" } ?: "en"
        vault.note("server")?.let {
            server.value = it
        }
        platform = Platform(platform = 1, os = "android", os_version = Build.VERSION.RELEASE)
        selectEngine(newEngine())
        groupLabel = { chat -> groups.name(chat) }
        netUp = connectivity.activeNetwork != null
        runCatching {
            connectivity.registerDefaultNetworkCallback(netCallback)
            watchingNet = true
        }
        openSaved()
        setContent {
            val joined = session.value
            val shape = shaped.intValue
            val configuration = remember(shape) { Configuration(resources.configuration) }
            val direction =
                if (configuration.layoutDirection == android.view.View.LAYOUT_DIRECTION_RTL) {
                    androidx.compose.ui.unit.LayoutDirection.Rtl
                } else {
                    androidx.compose.ui.unit.LayoutDirection.Ltr
                }
            BackHandler(enabled = joined == null && place.value != Place.Welcome && place.value != Place.Chats) {
                when (place.value) {
                    Place.Words -> if (!wordsBack()) place.value = Place.Setup
                    Place.Test -> place.value = Place.Setup
                    Place.Setup -> if (linkStage.value) closeLink() else place.value = Place.Welcome
                    Place.Welcome, Place.Chats -> Unit
                }
            }
            val accountDark =
                when ((settings["theme"] as? JsonPrimitive)?.contentOrNull) {
                    "dark" -> true
                    "light" -> false
                    else -> null
                }
            val dark =
                when (place.value) {
                    Place.Welcome -> welcomeDark.value ?: false
                    Place.Setup, Place.Words -> accountDark ?: welcomeDark.value
                    else -> accountDark
                }
            CompositionLocalProvider(
                androidx.compose.ui.platform.LocalConfiguration provides configuration,
                androidx.compose.ui.platform.LocalLayoutDirection provides direction,
                LocalDark provides dark,
                LocalTrying provides trying.value,
            ) {
                MaterialTheme(colorScheme = if (isDark()) darkColorScheme() else lightColorScheme()) {
                    key(accountScreen.value) {
                        CompositionLocalProvider(LocalProfiles provides profiles, LocalGroups provides groupHost) {
                            Box(Modifier.fillMaxSize()) {
                                ScriptNavigationEffect(joined == null && callPreview.value == null)
                                val detail = callDetail.value?.takeIf { it.first == talk.chat }
                                val bubble =
                                    detail?.let { talk.bySeq(it.second) }
                                        ?.takeIf { joined == null && callPreview.value == null }
                                Box(
                                    Modifier.fillMaxSize().then(
                                        if (bubble == null) Modifier else Modifier.clearAndSetSemantics {},
                                    ),
                                ) { Screen(joined) }
                                if (joined == null && callPreview.value == null) {
                                    if (detail != null && bubble != null) {
                                        val (chat, seq) = detail
                                        val (peer, name) = callPeer(chat)
                                        CallDetailScreen(
                                            bubble = bubble,
                                            peer = peer,
                                            name = name,
                                            events = callArchive.value,
                                            autoPlay = playCallOnOpen,
                                            loadRecording = { engine.replay(chat, seq) },
                                            removeRecording = { engine.removeRecording(chat, seq) },
                                            onBack = ::closeCallDetail,
                                        )
                                    }
                                    ringing.value?.let { call ->
                                        val (peer, name) = callPeer(call.chat, call.account)
                                        IncomingCall(
                                            peer = peer,
                                            name = name,
                                            recordingRequested = call.call?.record == true,
                                            onAnswer = { answer(call) },
                                            onDecline = {
                                                ringing.value = null
                                                engine.send(Command.DeclineCall(call.chat, call.seq))
                                            },
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    @Composable
    private fun Screen(joined: CallSession?) {
        val preview = callPreview.value
        if (joined != null) {
            val (peer, name) = callPeer(joined.chat)
            CallScreen(
                session = joined,
                peer = peer,
                name = name,
                microphone = { on ->
                    callPermission(Manifest.permission.RECORD_AUDIO, on) {
                        if (session.value === joined) joined.microphone(it)
                    }
                },
                video = { on ->
                    callPermission(Manifest.permission.CAMERA, on) {
                        if (session.value === joined) joined.video(it)
                    }
                },
                say = { said -> engine.send(Command.CallText(joined.chat, joined.callSeq, said)) },
                hangUp = { engine.send(Command.LeaveCall(joined.chat)) },
            )
        } else if (preview != null) {
            val (_, name) = callPeer(preview.chat)
            val local = me.value
            val ownName = local?.let { people[it]?.display_name ?: people[it]?.username } ?: username.value
            CallPreviewScreen(
                preview = preview,
                name = name,
                local = local,
                ownName = ownName,
                onBack = { callPreview.value = null },
                onMicrophone = { on ->
                    callPermission(Manifest.permission.RECORD_AUDIO, on) {
                        if (callPreview.value === preview) preview.microphone = it
                    }
                },
                onCamera = { on ->
                    callPermission(Manifest.permission.CAMERA, on) {
                        if (callPreview.value === preview) preview.camera = it
                    }
                },
                onJoin = { joinFromPreview(preview) },
            )
        } else {
            when (place.value) {
                Place.Welcome ->
                    Welcome(
                        language = language.value,
                        onLanguage = ::chooseLanguage,
                        page = welcomePage.value,
                        onPage = { welcomePage.value = it },
                        onTheme = { welcomeDark.value = it },
                        onConnect = {
                            welcomeDark.value = welcomeDark.value ?: false
                            place.value = Place.Setup
                        },
                    )
                Place.Setup ->
                    Box(Modifier.fillMaxSize()) {
                        Setup(
                            link = linkStage.value,
                            signingUp = signingUp.value,
                            address = address.value,
                            onAddress = ::onAddress,
                            onAddressBlur = { ensureServer(After.None) },
                            username = username.value,
                            onUsername = ::onUsername,
                            password = password.value,
                            onPassword = ::onPassword,
                            setupLink = setupPaste.value,
                            onSetupLink = ::onSetupPaste,
                            onSetupLinkBlur = { prepareLink(false) },
                            checking = checking.value,
                            reached = reached.value,
                            addressError = addressError.value?.let { getString(it) },
                            linkError = linkError.value?.let { getString(it) },
                            formError = formError.value,
                            signInNotice =
                                when (signInNotice.value) {
                                    LoginReason.RejectedSession -> getString(R.string.setup_session_rejected)
                                    LoginReason.MissingSession -> getString(R.string.setup_session_missing)
                                    LoginReason.Initial, null -> null
                                },
                            showCaptcha = captchaOn.value,
                            captchaImage = captchaImage.value,
                            captchaAnswer = captchaAnswer.value,
                            onCaptcha = ::onCaptcha,
                            onRefreshCaptcha = ::refreshCaptcha,
                            gap = gapField.value,
                            focusNonce = focusNonce.value,
                            busy = busy.value,
                            onPrimary = ::onPrimary,
                            onQuiet = ::onQuiet,
                        )
                        if (savedAccounts.isNotEmpty()) {
                            TextButton(
                                { choosingAccount.value = true },
                                Modifier.align(Alignment.TopEnd).windowInsetsPadding(WindowInsets.statusBars),
                            ) {
                                Text(
                                    stringResource(R.string.queue_switch_account),
                                    fontFamily = if (language.value == "fa" && !linkStage.value) keryxVazir else null,
                                )
                            }
                        }
                    }
                Place.Words ->
                    Words(
                        server = normalized(address.value),
                        username = username.value.trim().lowercase(),
                        phrase = words.value,
                        restore = wordsRestore.value,
                        error = wordsError.value,
                        busy = busy.value,
                        onGenerate = { count ->
                            wordsError.value = null
                            sendAccount(Command.GenerateWords(count))
                        },
                        onSet = { phrase ->
                            wordsError.value = null
                            busy.value = true
                            sendAccount(Command.SetWords(phrase))
                        },
                        onRestore = { phrase ->
                            wordsError.value = null
                            busy.value = true
                            sendAccount(Command.Restore(phrase))
                        },
                        onClearError = { wordsError.value = null },
                        onBindBack = { wordsBack = it },
                    )
                Place.Chats ->
                    Box(Modifier.fillMaxSize()) {
                        if (talk.chat != null) {
                            OpenedChat()
                        } else {
                            Box(
                                if (newMenu.value) Modifier.clearAndSetSemantics {} else Modifier,
                            ) {
                                ProvideTextStyle(conversationTextStyle()) {
                                    Chats(
                                        link = linkState.value,
                                        serverName = serverName.value,
                                        host = hostOf(server.value),
                                        people = people,
                                        me = me.value,
                                        unread = unreadCounts,
                                        rows = list.rows,
                                        found = found,
                                        foundFor = foundFor.value,
                                        folders = folders,
                                        search = messageSearch,
                                        scriptedSearch = scriptSearchPage,
                                        onScriptedSearchOpened = { id ->
                                            if (scriptSearchPage?.id == id) scriptSearchPage = null
                                            engine.scripts.navigated(id, null)
                                        },
                                        onSearch = ::searchPeople,
                                        onAccountSearch = ::searchDirectory,
                                        onOlder = {
                                            messageSearch.older()
                                            engine.send(Command.SearchOlder)
                                        },
                                        onHit = { hit ->
                                            openChat(hit.chat)
                                            talk.seeking = hit.seq
                                        },
                                        onPerson = { account -> engine.send(Command.StartChat(account.id)) },
                                        onOpen = { row -> openChat(row.id) },
                                        onProfile = { profileOf.value = it },
                                        onNew = { newMenu.value = true },
                                        profile = { account, clearance, back, dock -> PersonProfile(account, clearance, dock, back) },
                                        settings = { clearance, back, dock -> AccountSettings(clearance, dock, back) },
                                        onRequests = { chat -> groupOpen.value = chat to GroupSub.Requests },
                                        onInvitation = { invitationOpen.value = it },
                                        onAsked = { chat ->
                                            val asked = groups.asked[chat]
                                            foundOpen.value = FoundChat(chat, TYPE_GROUP, asked?.name.orEmpty(), null, 0)
                                        },
                                        onFound = { foundOpen.value = it },
                                    )
                                }
                            }
                        }
                        GroupLayers()
                        profileOf.value?.let { account ->
                            PersonProfile(account) { profileOf.value = null }
                        }
                        ownerProfileOf.value?.let { account ->
                            PersonProfile(account) { ownerProfileOf.value = null }
                        }
                        if (agentsOpen.value) {
                            AgentsScreen(agentAccounts, profiles, server.value, linkState.value) {
                                agentsOpen.value = false
                            }
                        }
                    }
                Place.Test -> Surface(Modifier.fillMaxSize()) { Bare() }
            }
        }
        if (joined == null) QueueDialogs()
    }

    @Composable
    private fun QueueDialogs() {
        DeviceDialogs()
        if (choosingAccount.value) {
            AlertDialog(
                onDismissRequest = { choosingAccount.value = false },
                title = { Text(stringResource(R.string.queue_accounts)) },
                text = {
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        for (account in savedAccounts) {
                            val worker = workers[account.key] ?: continue
                            val actions by worker.pendingActions.collectAsState()
                            Column(Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
                                TextButton({
                                    choosingAccount.value = false
                                    openAccount(account)
                                }) { Text("@${account.username} · ${account.address}") }
                                TextButton({
                                    choosingAccount.value = false
                                    queueOpen.value = worker
                                }) { Text(stringResource(R.string.queue_actions_count, actions.size)) }
                            }
                        }
                    }
                },
                confirmButton = {
                    TextButton({
                        choosingAccount.value = false
                        addAccount()
                    }) { Text(stringResource(R.string.queue_add_account)) }
                },
                dismissButton = {
                    TextButton({ choosingAccount.value = false }) { Text(stringResource(R.string.queue_close)) }
                },
            )
        }
        val queue = queueOpen.value
        if (queue != null && queuePassword.value == null) {
            val actions by queue.pendingActions.collectAsState()
            val error by queue.storageError.collectAsState()
            AlertDialog(
                onDismissRequest = { queueOpen.value = null },
                title = { Text(stringResource(R.string.queue_actions)) },
                text = {
                    Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        if (error != null) {
                            Text(stringResource(storageLabel(requireNotNull(error))))
                            TextButton(queue::retryStorage) { Text(stringResource(R.string.queue_retry)) }
                        }
                        if (actions.isEmpty() && error == null) Text(stringResource(R.string.queue_empty))
                        for (action in actions.values) {
                            val command = (action.command?.get("type") as? JsonPrimitive)?.contentOrNull
                            val chat = action.chat?.let { id -> list.rows.firstOrNull { it.id == id } }
                            if (chat != null && queue === engine) Text(label(chat, people, getString(R.string.saved_messages)))
                            val name = command?.replace('_', ' ')?.replaceFirstChar { it.titlecase(Locale.ROOT) }
                            Text(listOfNotNull(name, statusLine(action)).joinToString(" · "))
                            when (action.status.state) {
                                "needs_password" ->
                                    TextButton({ queuePassword.value = queue to action.id }) {
                                        Text(stringResource(R.string.queue_enter_password))
                                    }
                                "unsaved" ->
                                    TextButton({ queue.retryUnsaved(action.id) }) {
                                        Text(stringResource(R.string.queue_retry))
                                    }
                                "attachment_paused" ->
                                    Row {
                                        TextButton({ queue.retryFile(action.id) }) { Text(stringResource(R.string.queue_retry)) }
                                        TextButton({ queue.discardUpload(action.id) }) { Text(stringResource(R.string.queue_discard)) }
                                    }
                            }
                        }
                    }
                },
                confirmButton = {
                    TextButton({ queueOpen.value = null }) { Text(stringResource(R.string.queue_close)) }
                },
            )
        }
        val requested = queuePassword.value
        if (requested != null) {
            var entered by remember(requested) { mutableStateOf("") }
            AlertDialog(
                onDismissRequest = { queuePassword.value = null },
                title = { Text(stringResource(R.string.queue_username_password)) },
                text = {
                    OutlinedTextField(
                        value = entered,
                        onValueChange = { entered = it },
                        label = { Text(stringResource(R.string.password)) },
                        singleLine = true,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        visualTransformation = PasswordVisualTransformation(),
                    )
                },
                confirmButton = {
                    TextButton({
                        requested.first.sendPassword(requested.second, entered)
                        entered = ""
                        queuePassword.value = null
                    }, enabled = entered.isNotEmpty()) { Text(stringResource(R.string.queue_continue)) }
                },
                dismissButton = {
                    TextButton({ queuePassword.value = null }) { Text(stringResource(R.string.queue_close)) }
                },
            )
        }
        if (confirmLogout.value) {
            AlertDialog(
                onDismissRequest = { confirmLogout.value = false },
                title = { Text(stringResource(R.string.log_out)) },
                text = { Text(stringResource(R.string.queue_logout_pending)) },
                confirmButton = {
                    TextButton(::finishLogout) { Text(stringResource(R.string.log_out)) }
                },
                dismissButton = {
                    TextButton({ confirmLogout.value = false }) { Text(stringResource(R.string.queue_close)) }
                },
            )
        }
        val notice = actionNotice.value
        if (notice != null) {
            AlertDialog(
                onDismissRequest = { actionNotice.value = null },
                text = { Text(notice) },
                confirmButton = {
                    TextButton({ actionNotice.value = null }) { Text(stringResource(R.string.queue_close)) }
                },
            )
        }
    }

    @Composable
    private fun DeviceDialogs() {
        val target = endingDevice.value
        if (target != null) {
            var recovery by remember(target.id) { mutableStateOf("") }
            var ending by remember(target.id) { mutableStateOf(false) }
            var refusal by remember(target.id) { mutableStateOf<String?>(null) }
            val dismiss = { if (!ending) endingDevice.value = null }
            AlertDialog(
                onDismissRequest = dismiss,
                title = { Text(stringResource(R.string.device_end)) },
                text = {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text(deviceName(target))
                        OutlinedTextField(
                            recovery,
                            { recovery = it },
                            label = { Text(stringResource(R.string.agent_words)) },
                            enabled = !ending,
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
                            visualTransformation = PasswordVisualTransformation(),
                        )
                        if (ending) Text(stringResource(R.string.queue_queued))
                        refusal?.let { Text(it) }
                    }
                },
                confirmButton = {
                    TextButton({
                        ending = true
                        refusal = null
                        engine.submit(Command.Terminate(target.id, recovery.trim()), finished = { result ->
                            ending = false
                            if (result.status.state == "succeeded") {
                                recovery = ""
                                endingDevice.value = null
                                engine.send(Command.Devices)
                            } else {
                                refusal = statusLine(result)
                            }
                        })
                    }, enabled = !ending && recovery.isNotBlank()) { Text(stringResource(R.string.device_end)) }
                },
                dismissButton = {
                    TextButton(dismiss, enabled = !ending) { Text(stringResource(R.string.queue_close)) }
                },
            )
        } else if (devicesOpen.value) {
            AlertDialog(
                onDismissRequest = { devicesOpen.value = false },
                title = { Text(stringResource(R.string.devices)) },
                text = {
                    val devices = listedDevices.value
                    val self = engine.savedAccount?.device
                    Column(Modifier.verticalScroll(rememberScrollState())) {
                        if (devices == null) Text(stringResource(R.string.device_waiting))
                        for (device in devices.orEmpty()) {
                            val here = device.id == self
                            val suffix =
                                when {
                                    here -> stringResource(R.string.device_here)
                                    device.terminated_at != null -> stringResource(R.string.device_ended)
                                    else -> null
                                }
                            Text(listOfNotNull(deviceName(device), suffix).joinToString(" · "), Modifier.padding(top = 8.dp))
                            if (!here && device.terminated_at == null) {
                                TextButton({ endingDevice.value = device }) { Text(stringResource(R.string.device_end)) }
                            }
                        }
                    }
                },
                confirmButton = {
                    TextButton({ devicesOpen.value = false }) { Text(stringResource(R.string.queue_close)) }
                },
            )
        }
    }

    private fun deviceName(device: DeviceItem): String =
        listOfNotNull(device.os ?: device.web_platform, device.os_version ?: device.web_platform_version)
            .joinToString(" ").ifBlank { device.id }

    private fun statusLine(action: Event.Outbox): String =
        when (action.status.state) {
            "queued" -> getString(R.string.queue_queued)
            "attempting" -> getString(R.string.queue_sending)
            "retrying" -> getString(R.string.queue_retrying)
            "waiting_for_invitation" -> getString(R.string.suggestion_chat_invitation_pending)
            "needs_password" -> getString(R.string.queue_enter_password)
            "outcome_unknown" -> getString(R.string.queue_outcome_unknown)
            else ->
                action.status.error?.let { getString(storageLabel(it)) }
                    ?: action.failureCode()?.let { accountMessage(it, getString(R.string.queue_failed, it)) }
                    ?: getString(R.string.queue_queued)
        }

    @Composable
    private fun PersonProfile(
        account: String,
        dockClearance: Dp = 0.dp,
        dock: @Composable () -> Unit = {},
        onBack: () -> Unit,
    ) {
        ProfileScreen(
            account = account,
            mine = account == me.value,
            brief = people[account],
            onBack = onBack,
            onOwner = { if (it != account) ownerProfileOf.value = it },
            actions = actionsOf(account),
            dockClearance = dockClearance,
            dock = dock,
        )
    }

    @Composable
    private fun AccountSettings(
        dockClearance: Dp,
        dock: @Composable () -> Unit,
        onBack: () -> Unit,
    ) {
        ProfileSettings(
            looks =
                Looks(
                    theme = (settings["theme"] as? JsonPrimitive)?.contentOrNull ?: "system",
                    onTheme = { setSetting("theme", JsonPrimitive(it)) },
                    language = language.value,
                    onLanguage = { setSetting("lang", JsonPrimitive(it)) },
                ),
            server = listOfNotNull(serverName.value?.takeIf { it.isNotBlank() }, hostOf(server.value)).joinToString(" · "),
            onBack = onBack,
            dockClearance = dockClearance,
            dock = dock,
            onDevices = {
                devicesOpen.value = true
                engine.send(Command.Devices)
            },
            onAgents = { agentsOpen.value = true },
            onLogOut = ::logOut,
            onAccounts = { choosingAccount.value = true },
            onQueue = { queueOpen.value = engine },
        )
    }

    /** What groups and channels draw over the list or the chat: the + menu, making one, a group's page, an invitation, a findable chat. */
    @Composable
    private fun GroupLayers() {
        val known = list.rows.flatMap { row -> row.marks.map { it.account } }.distinct()
        if (newMenu.value) {
            NewMenu(onClose = { newMenu.value = false }) { type ->
                newMenu.value = false
                creatingType.value = type
            }
        }
        creatingType.value?.let { type ->
            CreateSheet(
                type = type,
                topicsDefault = false,
                creating = groups.creating != null,
                failure = groups.creationFailure,
                onClose = {
                    creatingType.value = null
                    groups.creationFailure = null
                },
                onCreate = ::create,
            )
        }
        groupOpen.value?.let { (chat, start) ->
            GroupPage(
                chat = chat,
                start = start,
                people = people,
                known = known,
                found = found,
                onSearch = ::searchDirectory,
                onBack = { groupOpen.value = null },
                onProfile = { profileOf.value = it },
                onMessage = { account ->
                    groupOpen.value = null
                    actionsOf(account).onMessage?.invoke()
                },
                onOffer = ::startOwnershipOffer,
            )
        }
        invitationOpen.value?.let { chat -> InvitationPage(chat, people) { invitationOpen.value = null } }
        foundOpen.value?.let { chat ->
            FoundPage(
                chat.chat,
                chat.type,
                groups.name(chat.chat) ?: chat.name,
                chat.username,
                chat.bio,
            ) { foundOpen.value = null }
        }
    }

    /**
     * Makes a group or channel. The list shows the new chat on top with nothing opened.
     */
    private fun create(made: NewChat) {
        groups.creationFailure = null
        groups.creating =
            engine.submit(
                Command.CreateChat(
                    chat_type = made.type,
                    username = made.username,
                    name = made.name.trim().ifEmpty { null },
                    bio = made.bio.trim().ifEmpty { null },
                    link_list = usable(made.links),
                    rules = made.rules.trim().ifEmpty { null },
                    topics = made.topics,
                    findable = made.findable,
                    options = made.switches.options(made.type),
                ),
            )
    }

    /** The accounts a text names as `@username` among the chat's members, kept inside the encryption. */
    private fun mentionsIn(
        chat: String,
        text: String,
    ): List<String> {
        val members = groups.members[chat] ?: return emptyList()
        val names = Regex("@([a-z0-9_]+)").findAll(text.lowercase()).map { it.groupValues[1] }.toSet()
        if (names.isEmpty()) return emptyList()
        return members.map { it.account }.filter { people[it]?.username in names }
    }

    /** A group's preview names its sender first, as drawn: "Sara: Draft is ready". A channel's posts do not. */
    private fun senderFirst(
        chat: String,
        mine: Boolean,
        account: String?,
        kind: Int?,
        preview: String,
    ): String {
        if (groups.info(chat)?.type != TYPE_GROUP || kind == CONTENT_REACTION) return preview
        val who = if (mine) getString(R.string.chat_you) else personName(account, people)
        return if (who.isEmpty()) preview else "$who: $preview"
    }

    /** A preview walked back to an older message, drawn as a live one is. */
    private fun walkedPreview(bubble: Bubble): String {
        val preview = previewOfBubble(bubble)
        val chat = talk.chat ?: return preview
        if (bubble.kind == CONTENT_GRAPH) return preview
        return groupPreview(chat, bubble.topic, senderFirst(chat, bubble.mine, bubble.account, bubble.kind, preview))
    }

    /** A group's preview with its topic's name before it while topics are on, chosen by the author. */
    private fun groupPreview(
        chat: String,
        topic: String?,
        preview: String,
    ): String {
        val info = groups.info(chat) ?: return preview
        if (!info.topicsOn) return preview
        val name = topic?.let { groups.topicNames[chat]?.get(it) } ?: getString(R.string.topic_general)
        return "$name: $preview"
    }

    /** English until FA is chosen. Kept as a plain note, and the activity is built again so the screen mirrors. */
    private fun chooseLanguage(code: String) {
        if (code == language.value) {
            return
        }
        saveScreenState { vault.setNote("lang", code) }
        localize(code)
    }

    private fun normalized(raw: String) = raw.trim().trimEnd('/')

    private fun hostOf(address: String): String {
        val host = android.net.Uri.parse(address).host
        return if (host.isNullOrEmpty()) address else host
    }

    private fun noticePreview(device: String): String {
        val name = deviceNames[device] ?: return getString(R.string.notice_new_device_bare)
        return getString(R.string.notice_new_device, name)
    }

    /** A notice as the self chat's preview and as a line in it. */
    private fun showNotice(event: Event.Notice) {
        val text = noticePreview(event.device)
        list.notice(event, text)
        talk.notice(event, text)
    }

    private fun searchPeople(text: String) {
        // The general search also looks through the phone's archive, chosen by the author.
        messageSearch.start(text)
        engine.send(Command.SearchMessages(text))
        searchDirectory(text)
    }

    private fun searchDirectory(text: String) {
        latestSearch = text
        if (text.isEmpty()) {
            found.clear()
            foundFor.value = ""
        } else if (directoryRequest == null) {
            requestDirectory(text)
        }
    }

    private fun requestDirectory(text: String) {
        directoryRequest = text
        engine.send(Command.Search(text))
    }

    private fun searchAnswered(accounts: List<AccountBrief>) {
        val requested = directoryRequest ?: return
        directoryRequest = null
        // Directory replies carry no query. Complete one request at a time and skip obsolete text.
        if (requested != latestSearch) {
            if (latestSearch.isNotEmpty()) requestDirectory(latestSearch)
            return
        }
        found.clear()
        found.addAll(accounts)
        for (account in accounts) people[account.id] = account
        foundFor.value = requested
    }

    /**
     * A kept login opens the list. The token is what was saved: without one, the welcome screen
     * stays, and a rejected session still falls back to Log in.
     */
    private fun openSaved() {
        val saved = vault.signedIn()
        if (saved.isEmpty()) return
        val host = vault.note("server")?.let { runCatching { serverHostname(it) }.getOrNull() }
        val last = vault.note("last")
        savedAccounts.addAll(saved)
        for (account in saved) {
            val worker = newEngine()
            workers[account.key] = worker
            worker.openSaved(account)
        }
        val active = saved.filterNot(SavedAccount::cleanup)
        val selected = active.firstOrNull { it.hostname == host && it.account == last } ?: active.firstOrNull()
        if (selected != null) openAccount(selected) else place.value = Place.Setup
    }

    private fun activeWorkers(): List<Engine> = (workers.values + engine).distinct()

    private fun newEngine(): Engine {
        lateinit var worker: Engine
        worker =
            Engine(
                applicationContext,
                vault,
                platform,
                { event -> runOnUiThread { if (!isDestroyed) workerEvent(worker, event) } },
                { output -> runOnUiThread { if (worker === engine) call(output) } },
                { counts ->
                    runOnUiThread {
                        if (worker === engine) {
                            groups.unread = counts
                            unreadCounts.clear()
                            for ((chat, count) in counts.chats) {
                                if (count > 0) unreadCounts[chat] = count
                            }
                        }
                    }
                },
                { chat, seq, status ->
                    runOnUiThread {
                        if (worker === engine) updateCallOutcome(chat, seq, status.outcome, status)
                    }
                },
                { runOnUiThread { if (worker === engine) blink() } },
                { account ->
                    workers.putIfAbsent(account.key, worker)
                    runOnUiThread {
                        val existing = savedAccounts.indexOfFirst { it.key == account.key }
                        if (existing < 0) savedAccounts.add(account) else savedAccounts[existing] = account
                        if (worker === engine && !account.cleanup) rememberSelection(account)
                    }
                },
                { base, id, command, tag ->
                    val existing = workers[serverHostname(base) to id]
                    if (existing != null && existing !== worker) {
                        runOnUiThread {
                            if (worker === engine && (tag == null || tag == accountTag)) {
                                selectEngine(existing)
                                accountTag = tag
                                if (tag == null) existing.send(command) else existing.send(tag, command)
                            }
                        }
                        true
                    } else {
                        false
                    }
                },
                { account ->
                    runOnUiThread {
                        workers.remove(account.key, worker)
                        savedAccounts.removeAll { it.key == account.key }
                        pausedWorkers.remove(worker)
                        cachedAccountEvents.remove(worker)
                        if (queueOpen.value === worker) queueOpen.value = null
                        linkedWorkers.remove(worker)
                        if (worker === engine) addAccount() else worker.close()
                    }
                },
                { key, status -> runOnUiThread { if (worker === engine) list.scriptStatus(key.chat, key.seq, status) } },
            )
        return worker
    }

    private fun selectEngine(next: Engine) {
        scriptSearchPage = null
        if (::engine.isInitialized) {
            val prior = engine
            if (prior === next) return
            accountTag = null
            captchaTag = null
            signInNotice.value = null
            if (prior !in workers.values) prior.close()
            session.value?.close()
            session.value = null
            window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            ringing.value = null
            callPreview.value = null
            callDetail.value = null
            callArchive.value = null
            profileOf.value = null
            ownerProfileOf.value = null
            agentsOpen.value = false
            groupOpen.value = null
            newMenu.value = false
            creatingType.value = null
            invitationOpen.value = null
            foundOpen.value = null
            threadOpen.value = null
            topicsSheet.value = false
            topicPage.value = null
            newTopic.value = null
            rulesSeen.clear()
            chats.clear()
            list.clear()
            folders.clear()
            groups.clear()
            ownershipDraft = null
            people.clear()
            messages.clear()
            notices.clear()
            deviceNames.clear()
            unreadCounts.clear()
            devicesOpen.value = false
            listedDevices.value = null
            endingDevice.value = null
            opening.clear()
            picking = null
            starting = null
            startingLocal = null
            outgoingCall = null
            messageSearch.start("")
            directoryRequest = null
            latestSearch = ""
            found.clear()
            foundFor.value = ""
            talk.reset()
            me.value = null
            settings.clear()
            queuePassword.value = null
            actionNotice.value = null
        }
        engine = next
        profiles = Profiles(next, people)
        agentAccounts = AgentAccounts(next)
        groupHost =
            GroupHost(
                groups,
                next,
                me = { me.value },
                connected = { linkState.value in setOf(Link.Connected, Link.Updating) },
                tagged = { command ->
                    val tag = nextAccountTag++
                    next.send(tag, command)
                    tag
                },
            )
        accountScreen.value += 1
        engine.inApp(foreground.value)
    }

    private fun openAccount(account: SavedAccount) {
        val worker = workers[account.key] ?: return
        if ((worker.savedAccount ?: account).cleanup) {
            queueOpen.value = worker
            return
        }
        selectEngine(worker)
        rememberSelection(account)
        server.value = account.address
        address.value = account.address
        me.value = account.account
        loadSettings(account.address, account.account)
        linkState.value =
            if (!netUp) {
                Link.Waiting
            } else if (worker in linkedWorkers) {
                Link.Updating
            } else {
                Link.Connecting
            }
        cachedAccountEvents[worker]?.values?.toList()?.forEach(::apply)
        val reason = pausedWorkers[worker]
        if (reason != null) {
            leaveForLogin(reason)
        } else {
            place.value = Place.Chats
            worker.send(Command.ChatList)
            worker.refreshUnread()
            if (netUp) probe()
            worker.pendingActions.value.values.firstOrNull { it.status.state == "needs_password" }?.let {
                queuePassword.value = worker to it.id
            }
        }
    }

    private fun rememberSelection(account: SavedAccount) {
        saveScreenState {
            vault.setNote("server", account.address)
            vault.setNote("last", account.account)
        }
    }

    private fun saveScreenState(save: () -> Unit) {
        try {
            save()
        } catch (failure: Exception) {
            actionNotice.value = getString(storageLabel(failure.storageError()))
        }
    }

    private fun workerEvent(
        worker: Engine,
        event: Event,
    ) {
        when (event) {
            Event.Online -> linkedWorkers.add(worker)
            Event.Offline, Event.LoggedOut, is Event.NeedLogin -> linkedWorkers.remove(worker)
            else -> Unit
        }
        val cacheKey =
            when (event) {
                is Event.SignedIn -> {
                    pausedWorkers.remove(worker)
                    "signed_in"
                }
                is Event.NeedLogin -> {
                    pausedWorkers[worker] = event.reason
                    null
                }
                is Event.Account -> "account/${event.account.id}"
                is Event.Chats, is Event.ChatPreviews -> "chats"
                is Event.ChatProfile -> "chat_profile/${event.chat}"
                is Event.Folders -> "folders"
                is Event.Kv -> "kv"
                is Event.OwnDevices -> "devices"
                is Event.DeviceList -> "device_list"
                else -> null
            }
        if (cacheKey != null && worker.savedAccount != null) {
            cachedAccountEvents.getOrPut(worker, ::LinkedHashMap)[cacheKey] = event
        }
        if (worker === engine) apply(event)
    }

    private fun addAccount() {
        selectEngine(newEngine())
        leaveForLogin()
        onAddress("")
    }

    /**
     * This account's settings from the copy in its folder, so the list opens in its theme before the
     * engine says who it is, and offline. The phone keeps a copy of the whole `kv`, chosen by the author.
     */
    private fun loadSettings(
        base: String,
        account: String?,
    ) {
        settings.clear()
        val kept =
            try {
                account?.let { vault.get(base, it, "kv") }
            } catch (failure: Exception) {
                actionNotice.value = getString(storageLabel(failure.storageError()))
                null
            } ?: return
        val list =
            try {
                wire.decodeFromString(ListSerializer(Setting.serializer()), kept.toString(Charsets.UTF_8))
            } catch (_: IllegalArgumentException) {
                return
            }
        for (setting in list) settings[setting.key] = setting.value
    }

    /** `kv`'s settings as core opened them: kept as this account's copy, and its language applied. */
    private fun settingsChanged(list: List<Setting>) {
        settings.clear()
        for (setting in list) settings[setting.key] = setting.value
        saveScreenState {
            me.value?.let { account ->
                val encoded = wire.encodeToString(ListSerializer(Setting.serializer()), list)
                vault.put(server.value, account, "kv", encoded.toByteArray())
            }
        }
        val code = (settings["lang"] as? JsonPrimitive)?.contentOrNull?.takeIf { it == "en" || it == "fa" } ?: return
        if (code == language.value) {
            pendingLanguage = null
        } else if (session.value != null) {
            // A call is never cut by another device's language, chosen by the author.
            pendingLanguage = code
        } else {
            switchLanguage(code)
        }
    }

    /** One setting of this account, shown at once and kept by core until the server takes it. */
    private fun setSetting(
        key: String,
        value: JsonElement,
    ) = engine.send(Command.Kv(set = listOf(Setting(key, value))))

    /** Kept as the plain note the next start reads, and the activity is built again so the screen mirrors. */
    private fun switchLanguage(code: String) {
        pendingLanguage = null
        saveScreenState { vault.setNote("lang", code) }
        localize(code)
    }

    /** A sticker just sent goes first in Recent, at most 20, as `recent.stickers` in `kv`. */
    private fun recentSticker(id: String) {
        val now = recentStickers()
        val next = (listOf(id) + now.filter { it != id }).take(RECENT_STICKERS)
        if (next != now) setSetting("recent.stickers", JsonArray(next.map(::JsonPrimitive)))
    }

    private fun recentStickers(): List<String> =
        (settings["recent.stickers"] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }.orEmpty()

    /** An emoji just reacted with goes first, at most 8, as `recent.reactions` in `kv`. */
    private fun recentReaction(emoji: String) {
        val now = recentReactions()
        val next = (listOf(emoji) + now.filter { it != emoji }).take(RECENT_REACTIONS)
        if (next != now) setSetting("recent.reactions", JsonArray(next.map(::JsonPrimitive)))
    }

    private fun recentReactions(): List<String> =
        (settings["recent.reactions"] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }.orEmpty()

    private val foreground = mutableStateOf(false)

    override fun onStart() {
        super.onStart()
        foreground.value = true
        activeWorkers().forEach { it.inApp(true) }
    }

    override fun onStop() {
        foreground.value = false
        activeWorkers().forEach { it.inApp(false) }
        super.onStop()
    }

    /** Each try drops the title's dots for half a second, chosen by the author. */
    private fun blink() {
        val gen = ++blinkGen
        trying.value = true
        window.decorView.postDelayed({ if (gen == blinkGen) trying.value = false }, 500)
    }

    private fun logOut() {
        if (engine.hasPendingWork()) {
            confirmLogout.value = true
        } else {
            finishLogout()
        }
    }

    private fun finishLogout() {
        confirmLogout.value = false
        leaving = true
        engine.send(Command.LogOut)
    }

    /** The list closes with nothing said. The address stays. The name and the password do not. */
    private fun leaveForLogin(reason: LoginReason = LoginReason.Initial) {
        signInNotice.value = reason.takeUnless { it == LoginReason.Initial }
        accountTag = null
        captchaTag = null
        profileOf.value = null
        ownerProfileOf.value = null
        agentsOpen.value = false
        agentAccounts.clear()
        settings.clear()
        probeGen++
        leaving = false
        username.value = ""
        password.value = ""
        formError.value = null
        addressError.value = null
        linkError.value = null
        wordsError.value = null
        signingUp.value = false
        busy.value = false
        place.value = Place.Setup
    }

    /** A public probe describes reachability. Only the authenticated worker asks for sign-in. */
    private fun probe() {
        if (place.value != Place.Chats || !netUp || !linkState.value.reconnecting) return
        val gen = ++probeGen
        val worker = engine
        worker.look(server.value) { reach, name ->
            runOnUiThread {
                if (worker !== engine || gen != probeGen) return@runOnUiThread
                if (place.value != Place.Chats || !linkState.value.reconnecting) return@runOnUiThread
                if (reach == Reach.Answers) {
                    serverName.value = name
                    linkState.value = Link.Connecting
                } else {
                    linkState.value = Link.ServerUnavailable
                }
                window.decorView.postDelayed({
                    if (gen == probeGen && worker === engine) probe()
                }, 2000)
            }
        }
    }

    private val Link.reconnecting: Boolean
        get() = this == Link.Connecting || this == Link.ServerUnavailable

    private fun previewOfBubble(bubble: Bubble): String {
        val text = bubble.text?.takeIf { it.isNotBlank() }
        bubble.line?.let { return lineWords(this, it.action, bubble.account.orEmpty(), it.accountList, me.value, people) }
        return when (bubble.kind) {
            1 -> getString(R.string.kind_voice)
            2 -> text?.let { getString(R.string.kind_reacted, it) } ?: getString(R.string.kind_reacted, "").trim()
            3 -> text ?: getString(R.string.kind_photo)
            4 -> text ?: getString(R.string.kind_music)
            5 -> text ?: getString(R.string.kind_video)
            6 -> text ?: getString(R.string.kind_doc)
            7 -> text ?: getString(R.string.kind_file)
            8 -> callLabel(bubble.callOutcome == 0)
            9 -> text ?: getString(R.string.kind_bundle)
            CONTENT_QUESTION -> text ?: bubble.question?.let(::firstQuestion).orEmpty()
            CONTENT_ANSWER -> getString(R.string.kind_answered)
            CONTENT_STICKER -> getString(R.string.kind_sticker)
            CONTENT_SUGGESTION -> text ?: suggestionPreview(bubble.suggestion)
            CONTENT_ACTIVITY -> text ?: getString(R.string.activity_label)
            CONTENT_GRAPH -> graphPreview(bubble.graph)
            CONTENT_OWNERSHIP_OFFER -> getString(R.string.ownership_offer)
            else -> text.orEmpty()
        }
    }

    private fun previewOf(message: Shown): String {
        val text = message.text?.takeIf { it.isNotBlank() }
        return when (message.content_kind) {
            1 -> getString(R.string.kind_voice)
            2 -> getString(R.string.kind_reacted, message.emoji.orEmpty()).trim()
            3 -> text ?: getString(R.string.kind_photo)
            4 -> text ?: getString(R.string.kind_music)
            5 -> text ?: getString(R.string.kind_video)
            6 -> text ?: getString(R.string.kind_doc)
            7 -> text ?: getString(R.string.kind_file)
            8 -> callLabel(message.call_outcome == 0)
            9 -> text ?: getString(R.string.kind_bundle)
            CONTENT_QUESTION -> text ?: message.question?.let(::firstQuestion).orEmpty()
            CONTENT_ANSWER -> getString(R.string.kind_answered)
            CONTENT_STICKER -> getString(R.string.kind_sticker)
            CONTENT_SUGGESTION -> text ?: suggestionPreview(message.suggestion)
            CONTENT_ACTIVITY -> text ?: getString(R.string.activity_label)
            CONTENT_GRAPH -> graphPreview(message.graph)
            CONTENT_OWNERSHIP_OFFER -> getString(R.string.ownership_offer)
            CONTENT_SCRIPT_REQUEST -> message.script_request?.title?.let(::firstLine) ?: getString(R.string.script_request)
            else -> text.orEmpty()
        }
    }

    private fun listPreview(message: Shown): String {
        val preview = previewOf(message)
        if (preview.isBlank() && message.problem != null) return getString(R.string.preview_unreadable)
        if (message.content_kind == CONTENT_GRAPH) return preview
        return groupPreview(
            message.chat,
            message.topic,
            senderFirst(message.chat, message.mine, message.account, message.content_kind, preview),
        )
    }

    private fun graphPreview(graph: JsonObject?): String = graph.graphTitle?.let(::firstLine) ?: getString(graph.graphKind.label)

    /** A suggestion with no text: the folder it suggests, or "Suggestion" for an action this client does not know. */
    private fun suggestionPreview(suggestion: Suggestion?): String =
        suggestion?.folder?.let { getString(R.string.suggestion_preview, it.name.trim()) } ?: getString(R.string.suggestion_unknown)

    private fun callLabel(missed: Boolean) = getString(if (missed) R.string.call_missed else R.string.call_title)

    private fun onAddress(value: String) {
        address.value = value
        addressError.value = null
        formError.value = null
        if (gapField.value == "address") gapField.value = ""
        if (normalized(value) != checkedAddress) {
            signInNotice.value = null
            accountTag = null
            checkGeneration += 1
            pendingAddress = null
            checking.value = false
            reached.value = false
            checkedAddress = null
            registration.value = null
            captchaOn.value = false
            clearCaptcha()
            signingUp.value = false
            afterCheck = After.None
        }
    }

    private fun onUsername(value: String) {
        username.value = value
        formError.value = null
        if (gapField.value == "username") gapField.value = ""
    }

    private fun onPassword(value: String) {
        password.value = value
        formError.value = null
        if (gapField.value == "password") gapField.value = ""
    }

    private fun onCaptcha(value: String) {
        captchaAnswer.value = value
        formError.value = null
        if (gapField.value == "captcha") gapField.value = ""
    }

    private fun onSetupPaste(value: String) {
        setupPaste.value = value
        linkError.value = null
        addressError.value = null
        formError.value = null
        if (gapField.value == "link") gapField.value = ""
        setupToken.value = null
        linkBase = null
        checkGeneration += 1
        pendingAddress = null
        checking.value = false
        reached.value = false
        checkedAddress = null
        registration.value = null
        captchaOn.value = false
        clearCaptcha()
    }

    private fun clearCaptcha() {
        captchaTag = null
        captchaId.value = null
        captchaImage.value = null
        captchaAnswer.value = ""
    }

    /** Asks this address what it allows. A check already running for it is left to finish. */
    private fun ensureServer(next: After) {
        val base = normalized(if (linkStage.value) linkBase ?: return else address.value)
        if (!linkStage.value && base.isEmpty()) {
            checking.value = false
            reached.value = false
            addressError.value = R.string.setup_need_address
            return
        }
        afterCheck = next
        if (base == checkedAddress || base == pendingAddress) {
            if (registration.value != null) {
                finishCheck(registration.value == true)
            }
            return
        }
        check(base)
    }

    private fun check(base: String) {
        if (engine.savedAccount != null && engine.base != base) selectEngine(newEngine())
        val id = ++checkGeneration
        pendingAddress = base
        checking.value = true
        reached.value = false
        addressError.value = null
        engine.use(base) { reach ->
            runOnUiThread {
                if (id != checkGeneration) {
                    return@runOnUiThread
                }
                pendingAddress = null
                checking.value = false
                when (reach) {
                    Reach.NotAddress -> failAddress(R.string.setup_need_address)
                    Reach.Unreachable -> failAddress(R.string.setup_unreachable)
                    Reach.NotKeryx -> failAddress(R.string.setup_not_keryx)
                    Reach.Answers -> {
                        addressError.value = null
                        checkedAddress = base
                        server.value = base
                        reached.value = true
                    }
                }
            }
        }
    }

    private fun failAddress(message: Int) {
        addressError.value = message
        checkedAddress = null
        reached.value = false
        checking.value = false
        registration.value = null
        afterCheck = After.None
    }

    private fun finishCheck(open: Boolean) {
        val next = afterCheck
        afterCheck = After.None
        when (next) {
            After.EnterSignUp ->
                if (open) {
                    signingUp.value = true
                } else {
                    formError.value = getString(R.string.setup_registration_closed)
                }
            After.LogIn -> submit(false)
            After.SignUp ->
                if (open) {
                    submit(true)
                } else {
                    formError.value = getString(R.string.setup_registration_closed)
                }
            After.SetupLink -> submitLink()
            After.None -> Unit
        }
    }

    private fun sendAccount(command: Command) {
        val tag = nextAccountTag++
        accountTag = tag
        engine.send(tag, command)
    }

    private fun requestCaptcha() {
        val tag = nextAccountTag++
        captchaTag = tag
        engine.send(tag, Command.Captcha)
    }

    private fun captchaValue(): CaptchaAnswer? {
        val id = captchaId.value ?: return null
        val answer = captchaAnswer.value.trim()
        if (answer.isEmpty()) {
            return null
        }
        return CaptchaAnswer(id, answer)
    }

    private fun submit(signUp: Boolean) {
        val name = username.value.trim().lowercase()
        if (name.isEmpty() || password.value.isEmpty()) {
            return
        }
        val picture = captchaValue()
        if (captchaOn.value && picture == null) {
            return
        }
        formError.value = null
        busy.value = true
        sendAccount(
            if (signUp) {
                Command.SignUp(name, password.value, captcha = picture)
            } else {
                Command.LogIn(name, password.value, captcha = picture)
            },
        )
    }

    /** The first box with nothing in it, in the order they are shown. */
    private fun emptyBox(): String? {
        if (linkStage.value) {
            if (setupPaste.value.isBlank()) return "link"
        } else if (normalized(address.value).isEmpty()) {
            return "address"
        }
        if (!linkStage.value && username.value.trim().isEmpty()) return "username"
        if (password.value.isEmpty()) return "password"
        if (captchaOn.value && captchaAnswer.value.trim().isEmpty()) return "captcha"
        return null
    }

    private fun showGap(field: String) {
        gapField.value = field
        focusNonce.value += 1
        formError.value = null
        if (field == "address") addressError.value = R.string.setup_need_address
    }

    private fun onPrimary() {
        if (busy.value) {
            return
        }
        val gap = emptyBox()
        if (gap != null) {
            showGap(gap)
            return
        }
        if (linkStage.value) {
            prepareLink(true)
        } else {
            ensureServer(if (signingUp.value) After.SignUp else After.LogIn)
        }
    }

    private fun onQuiet() {
        if (busy.value) {
            return
        }
        formError.value = null
        if (linkStage.value) {
            closeLink()
            return
        }
        if (signingUp.value) {
            signingUp.value = false
            return
        }
        when (registration.value) {
            false -> formError.value = getString(R.string.setup_registration_closed)
            true -> signingUp.value = true
            null -> ensureServer(After.EnterSignUp)
        }
    }

    private fun refreshCaptcha() {
        captchaAnswer.value = ""
        captchaId.value = null
        captchaImage.value = null
        requestCaptcha()
    }

    // Kept with the setup-link form while its entry point is hidden.
    private fun openLink() {
        linkStage.value = true
        setupPaste.value = ""
        setupToken.value = null
        linkBase = null
        linkError.value = null
        formError.value = null
        addressError.value = null
        password.value = ""
        checkedAddress = null
        pendingAddress = null
        checking.value = false
        reached.value = false
        registration.value = null
        captchaOn.value = false
        clearCaptcha()
        checkGeneration += 1
        afterCheck = After.None
        signingUp.value = false
    }

    private fun closeLink() {
        linkStage.value = false
        setupToken.value = null
        linkBase = null
        linkError.value = null
        formError.value = null
        addressError.value = null
        password.value = ""
        checkedAddress = null
        pendingAddress = null
        checking.value = false
        reached.value = false
        registration.value = null
        captchaOn.value = false
        clearCaptcha()
        checkGeneration += 1
        afterCheck = After.None
    }

    private fun onFeatures(event: Event.Features) {
        registration.value = event.registration
        captchaOn.value = event.captcha
        serverName.value = event.name?.trim()?.ifEmpty { null }
        if (event.captcha && captchaImage.value == null) {
            requestCaptcha()
        }
        finishCheck(event.registration)
    }

    private fun accountFailure(
        tag: Long?,
        code: String,
    ) {
        if (tag == null) return
        if (tag == captchaTag) {
            captchaTag = null
            if (place.value == Place.Setup && captchaOn.value) formError.value = getString(R.string.setup_captcha_failed)
            return
        }
        if (tag != accountTag) return
        accountTag = null
        busy.value = false
        val error =
            getString(
                when (code) {
                    "offline" -> R.string.setup_unreachable
                    "bad_login" -> R.string.setup_bad_login
                    "captcha_wrong" -> R.string.setup_captcha_wrong
                    "username_taken" -> R.string.setup_username_taken
                    "registration_closed" -> R.string.setup_registration_closed
                    "bad_link" -> R.string.link_unknown
                    "link_used" -> R.string.link_used
                    "link_expired" -> R.string.link_expired
                    "wrong_words" -> R.string.wrong_words
                    "bad_words" -> R.string.bad_checksum
                    "bad_password" -> R.string.profile_password_wrong
                    "keys_set" -> R.string.keys_set
                    "wrong_account" -> R.string.setup_account_mismatch
                    "bad_reply" -> R.string.setup_unexpected_reply
                    else -> if (place.value == Place.Words) R.string.setup_recovery_failed else R.string.setup_account_failed
                },
            )
        when (place.value) {
            Place.Setup -> formError.value = error
            Place.Words -> wordsError.value = error
            else -> Unit
        }
    }

    private fun accountMessage(
        code: String,
        message: String,
    ) = when (code) {
        "bad_link" -> getString(R.string.link_unknown)
        "link_used" -> getString(R.string.link_used)
        "link_expired" -> getString(R.string.link_expired)
        "wrong_words" -> getString(R.string.wrong_words)
        "bad_words" -> getString(R.string.bad_checksum)
        "bad_password" -> getString(R.string.profile_password_wrong)
        "keys_set" -> getString(R.string.keys_set)
        "no_key_packages", "words_not_set" -> getString(R.string.direct_peer_keys_missing)
        "direct_devices_changed" -> getString(R.string.direct_keys_changed)
        else -> message
    }

    /** A pasted `https://server/setup#token`. A missing token is reported apart from a link that is not one. */
    private data class ParsedLink(
        val base: String,
        val token: String?,
    )

    private fun parseSetupLink(raw: String): ParsedLink? {
        val uri = android.net.Uri.parse(raw.trim())
        val scheme = uri.scheme?.lowercase()
        val host = uri.host
        if ((scheme != "http" && scheme != "https") || host.isNullOrEmpty()) {
            return null
        }
        if (uri.path?.trimEnd('/') != "/setup") {
            return null
        }
        val port = if (uri.port == -1) "" else ":${uri.port}"
        val token =
            try {
                uri.fragment?.let { java.net.URLDecoder.decode(it, Charsets.UTF_8.name()) }?.takeIf { it.isNotEmpty() }
            } catch (_: IllegalArgumentException) {
                return null
            }
        return ParsedLink("$scheme://$host$port", token)
    }

    private fun prepareLink(submit: Boolean) {
        if (setupPaste.value.isBlank()) {
            return
        }
        val parsed = parseSetupLink(setupPaste.value)
        if (parsed == null) {
            linkError.value = R.string.link_unknown
            return
        }
        if (parsed.token == null) {
            linkError.value = R.string.setup_missing
            return
        }
        linkError.value = null
        setupToken.value = parsed.token
        linkBase = parsed.base
        if (submit) {
            afterCheck = After.SetupLink
        }
        if (parsed.base == checkedAddress && registration.value != null) {
            if (submit) {
                finishCheck(registration.value == true)
            }
            return
        }
        if (parsed.base != pendingAddress) {
            check(parsed.base)
        }
    }

    private fun submitLink() {
        val token = setupToken.value ?: return
        if (password.value.isEmpty()) {
            return
        }
        val picture = captchaValue()
        if (captchaOn.value && picture == null) {
            return
        }
        formError.value = null
        busy.value = true
        sendAccount(Command.Setup(token, password.value, captcha = picture))
    }

    /** Rotating keeps this activity, so this runs only when it really goes: nothing it started runs on. */
    override fun onDestroy() {
        if (watchingNet) connectivity.unregisterNetworkCallback(netCallback)
        session.value?.close()
        session.value = null
        activeWorkers().forEach(Engine::close)
        super.onDestroy()
    }

    private fun apply(event: Event) {
        if (event is Event.Error && event.scope != null) {
            if (event.scope != FailureScope.Presence) accountFailure(event.tag, event.code)
            return
        }
        profiles.apply(event)
        agentAccounts.apply(event)
        folders.apply(event)
        groups.apply(event, me.value)
        happened.add(0, event::class.simpleName ?: "?")
        if (happened.size > 40) {
            happened.removeAt(happened.lastIndex)
        }
        when (event) {
            is Event.Outbox -> {
                val creating = groups.creating == event.id
                if (creating && (event.status.state == "unsaved" || event.failureCode() != null)) {
                    groups.creating = null
                    groups.creationFailure = event
                }
                if (event.status.state == "needs_password" && queuePassword.value == null) {
                    queuePassword.value = engine to event.id
                }
                talk.outbox(event, me.value)
                showQueuedSend(event)
                if (event.status.state == "unsaved" || event.failureCode()?.let { it != "invitation_declined" } == true) {
                    val code = event.failureCode() ?: "storage_io"
                    val message = statusLine(event)
                    talk.refused(code)
                    val command = (event.command?.get("type") as? JsonPrimitive)?.contentOrNull
                    if (place.value == Place.Chats && command == "start_chat") {
                        actionNotice.value = message
                    } else if (place.value == Place.Chats && profileOf.value == null && !agentsOpen.value &&
                        (!creating || creatingType.value == null)
                    ) {
                        android.widget.Toast.makeText(this, message, android.widget.Toast.LENGTH_LONG).show()
                    }
                }
            }
            is Event.StorageFailed -> {
                val message = getString(storageLabel(event.error))
                if (place.value == Place.Words) {
                    busy.value = false
                    wordsError.value = message
                } else if (place.value == Place.Setup) {
                    busy.value = false
                    formError.value = message
                } else {
                    actionNotice.value = message
                }
            }
            is Event.Words -> words.value = event.words
            is Event.Features -> onFeatures(event)
            is Event.Captcha -> {
                captchaTag = null
                captchaId.value = event.id
                captchaImage.value = event.image
                captchaAnswer.value = ""
            }
            is Event.Registered -> {
                accountTag = null
                busy.value = false
                signingUp.value = false
                formError.value = null
                clearCaptcha()
                if (captchaOn.value) {
                    requestCaptcha()
                }
            }
            is Event.SignedIn -> {
                accountTag = null
                signInNotice.value = null
                me.value = event.account
                loadSettings(server.value, event.account)
                if (event.device != null) words.value = null
                // A new account takes the welcome screen's language as its first value, chosen by the author.
                if (event.device != null && freshAccount) {
                    freshAccount = false
                    setSetting("lang", JsonPrimitive(language.value))
                }
                busy.value = false
                afterCheck = After.None
                if (event.device != null && (place.value == Place.Words || place.value == Place.Setup)) {
                    place.value = Place.Chats
                    if (linkState.value != Link.Connected && linkState.value != Link.Updating) {
                        linkState.value = if (netUp) Link.Connecting else Link.Waiting
                        if (linkState.value == Link.Connecting) probe()
                    } else {
                        engine.look(server.value) { reach, name ->
                            runOnUiThread {
                                if (place.value == Place.Chats && reach == Reach.Answers) serverName.value = name
                            }
                        }
                    }
                }
            }
            is Event.NeedLogin -> {
                if (place.value == Place.Chats ||
                    (place.value == Place.Words && event.reason != LoginReason.Initial)
                ) {
                    leaveForLogin(event.reason)
                } else if (place.value == Place.Setup && event.reason != LoginReason.Initial) {
                    signInNotice.value = event.reason
                }
            }
            is Event.Answered -> if (event.code != null) accountFailure(event.tag, event.code)
            is Event.Online -> {
                if (netUp) linkState.value = Link.Updating
                probeGen++
            }
            is Event.Offline -> {
                if (ownershipDraft != null) {
                    ownershipDraft = null
                    groups.sendingOffer = false
                    groups.offerError = "offline"
                }
                linkState.value = if (netUp) Link.Connecting else Link.Waiting
                if (linkState.value == Link.Connecting && place.value == Place.Chats) probe()
            }
            is Event.Account -> people[event.account.id] = event.account
            is Event.Kv -> settingsChanged(event.setting_list)
            is Event.NeedWords -> {
                accountTag = null
                freshAccount = !event.restore
                busy.value = false
                afterCheck = After.None
                wordsRestore.value = event.restore
                wordsError.value = null
                words.value = null
                if (!event.restore) sendAccount(Command.GenerateWords(12))
                place.value = Place.Words
            }
            is Event.Chats -> {
                chats.clear()
                chats.addAll(event.chat_list)
                list.replace(event.chat_list)
                // The first list comes from what this device kept, before any connection: only one
                // that follows `Online` says the server was reached.
                if (netUp && linkState.value == Link.Updating) {
                    linkState.value = Link.Connected
                    probeGen++
                }
            }
            is Event.ChatPreviews -> {
                chats.clear()
                chats.addAll(event.chat_list)
                list.replace(event.chat_list)
                for (preview in event.preview_list) {
                    val label =
                        when (val content = preview.content) {
                            is PreviewContent.Message -> listPreview(content.message)
                            is PreviewContent.Line ->
                                groupPreview(
                                    preview.chat,
                                    null,
                                    lineWords(this, content.action, content.account, content.account_list, me.value, people),
                                )
                            is PreviewContent.Notice -> noticePreview(content.device)
                            PreviewContent.Unreadable -> getString(R.string.preview_unreadable)
                        }
                    list.preview(preview, label)
                    engine.scripts.ui.value.cards[ScriptKey(preview.chat, preview.seq)]?.let {
                        list.scriptStatus(preview.chat, preview.seq, it.previewStatus())
                    }
                }
            }
            is Event.Message -> {
                val message = event.message
                val known = list.rows.any { it.id == message.chat }
                list.message(message, listPreview(message))
                talk.message(message)
                if (!known) engine.send(Command.ChatList)
                if (message.chat == chosen.value) messages.add(message)
                // A call kept from the last run is not ringing: only one that arrives live is.
                val live = linkState.value == Link.Updating || linkState.value == Link.Connected
                if (live && message.call != null && !message.mine && message.call_outcome == null &&
                    message.call_ended_at == null && session.value == null
                ) {
                    ringing.value = message
                }
            }
            is Event.Pending -> {
                talk.pending(event)
                if (event.chat == starting && event.content_kind == CONTENT_CALL) {
                    startingLocal = event.local
                    starting = null
                }
                if (event.text != null || event.handles.isNotEmpty()) {
                    list.pending(event.chat, event.text ?: getString(R.string.kind_file))
                } else if (event.kind == 0 && event.sticker != null) {
                    list.pending(event.chat, getString(R.string.kind_sticker))
                } else if (event.kind == 0 && event.answer != null) {
                    list.pending(event.chat, getString(R.string.kind_answered))
                } else if (event.kind == 0 && event.emoji != null) {
                    list.pending(event.chat, getString(R.string.kind_reacted, event.emoji))
                }
            }
            // A group joined by Welcome may bring only lines, so a chat not listed yet asks for the list.
            is Event.ChatReady -> {
                ownershipDraft?.takeIf { it.direct == event.chat }?.let { sendOwnershipOffer(it, event.chat) }
                if (list.rows.none { it.id == event.chat }) engine.send(Command.ChatList)
            }
            is Event.Line -> {
                if (list.rows.none { it.id == event.chat }) engine.send(Command.ChatList)
                list.line(
                    event,
                    groupPreview(event.chat, null, lineWords(this, event.action, event.account, event.account_list, me.value, people)),
                )
                talk.line(event)
            }
            is Event.ChatLeft -> {
                if (talk.chat == event.chat) {
                    threadOpen.value = null
                    topicsSheet.value = false
                    talk.close()
                }
                if (groupOpen.value?.first == event.chat) groupOpen.value = null
                engine.send(Command.ChatList)
            }
            is Event.Stickers -> stickerPacks.value = event.pack_list
            is Event.Emoji -> emojiGroups.value = event.group_list
            is Event.StickerImage -> stickersKept[event.sticker] = true
            is Event.StickerMissing -> stickersGone[event.sticker] = true
            is Event.Sent -> {
                talk.sent(event)
                if (event.local == startingLocal) {
                    startingLocal = null
                    list.showCall(event.chat, event.seq, event.saved_at, mine = true, preview = callLabel(false))
                    engine.send(Command.JoinCall(event.chat, event.seq, record = callDevices.record))
                } else {
                    list.sent(event.chat, event.seq, event.saved_at)
                }
                if (event.chat == chosen.value && place.value == Place.Test) choose(event.chat)
                list.walkBack(event.chat, talk, ::walkedPreview)
            }
            is Event.Marks -> list.marks(event.chat, event.mark)
            is Event.Edited -> talk.edited(event)
            is Event.Deleted -> {
                // The server already walked this chat's preview and time back, and its list says how
                // far, for a chat that is not open too.
                val last = list.rows.any { it.id == event.chat && it.lastSeq == event.target_seq }
                if (callDetail.value == (event.chat to event.target_seq)) closeCallDetail()
                talk.deleted(event.chat, event.target_seq)
                talk.chat?.let { list.walkBack(it, talk, ::walkedPreview) }
                if (last) engine.send(Command.ChatList)
            }
            is Event.Removed -> {
                // A removed topic's rows come only as these, so a chat not open asks for the list,
                // whose preview the server already walked back.
                val last = list.rows.any { it.id == event.chat && it.lastSeq == event.seq }
                if (callDetail.value == (event.chat to event.seq)) closeCallDetail()
                talk.deleted(event.chat, event.seq)
                talk.chat?.let { list.walkBack(it, talk, ::walkedPreview) }
                if (last && talk.chat != event.chat) engine.send(Command.ChatList)
            }
            is Event.PageLoaded -> {
                if (event.chat == talk.chat) {
                    loadingOlder = false
                    talk.page(event.has_older)
                }
            }
            is Event.Draft -> talk.drafted(event)
            is Event.Times -> {
                // A next page is added under the ones shown; anything else starts the list again.
                val shown = timesAnswer.value
                timesAnswer.value =
                    if (shown != null && shown.seq == event.seq && shown.asking) {
                        TimesAnswer(event.seq, shown.member_list.orEmpty() + event.member_list, event.more)
                    } else {
                        TimesAnswer(event.seq, event.member_list, event.more)
                    }
            }
            is Event.Failed -> {
                talk.failed(event)
                happened[0] = "Failed: ${event.code}"
                if (event.local == startingLocal) {
                    startingLocal = null
                    outgoingCall = null
                    callDevices = CallDevices()
                    if (event.code == "call_setup_failed") {
                        actionNotice.value = getString(R.string.call_setup_failed)
                    }
                }
            }
            is Event.CallEvent -> callEvent(event.event)
            is Event.CallArchive -> {
                if (callDetail.value == (event.chat to event.call_seq)) callArchive.value = event.event_list
            }
            is Event.FileJob -> {
                val file = event.attachment?.file
                if (file != null && event.status.state == "available") opening.remove(file)?.let(::openAttachment)
            }
            is Event.MessageHits -> messageSearch.take(event)
            is Event.Notice -> {
                notices[event.chat to event.seq] = event
                showNotice(event)
                if (event.device !in deviceNames && !devicesAsked) {
                    devicesAsked = true
                    engine.send(Command.Devices)
                }
            }
            is Event.DeviceList -> {
                listedDevices.value = event.reply.device_list
                devicesAsked = false
                for (device in event.reply.device_list) {
                    val os = device.os?.replaceFirstChar { it.titlecase(Locale.ROOT) }
                    val name = listOfNotNull(os ?: device.web_platform, device.os_version ?: device.web_platform_version).joinToString(" ")
                    if (name.isNotBlank()) deviceNames[device.id] = name
                }
                notices.values.forEach(::showNotice)
            }
            is Event.SearchResults -> {
                searchAnswered(event.account_list)
                event.account_list.firstOrNull { it.username == lookingFor }?.let {
                    engine.send(Command.StartChat(it.id))
                }
            }
            is Event.Started -> {
                // A group or channel made here shows on top of the list with nothing opened, chosen by the author.
                val offer = ownershipDraft?.takeIf { it.account == event.account && it.direct == null }
                if (offer != null) {
                    ownershipDraft = offer.copy(direct = event.chat)
                } else if (groups.creating == event.chat) {
                    groups.creating = null
                    creatingType.value = null
                    groups.fresh = event.chat
                } else if (place.value == Place.Chats) {
                    openChat(event.chat)
                } else {
                    choose(event.chat)
                }
                engine.send(Command.ChatList)
            }
            is Event.Error -> {
                val offer = ownershipDraft
                if (offer != null && offer.tag == event.tag) {
                    ownershipDraft = null
                    groups.sendingOffer = false
                    groups.offerError = event.code
                }
                happened[0] = "Error: ${event.code}"
                if (place.value == Place.Setup || place.value == Place.Words) return
                if (event.code == "not_joined" || event.code == "no_device") {
                    starting = null
                    startingLocal = null
                    outgoingCall = null
                    callDevices = CallDevices()
                }
                talk.refused(event.code)
                timesAnswer.value?.let {
                    if (it.member_list == null) timesAnswer.value = it.copy(member_list = emptyList())
                    // A next page that failed is not asked again on its own.
                    if (it.asking) timesAnswer.value = it.copy(more = false, asking = false)
                }
                busy.value = false
                if (place.value == Place.Chats && directoryRequest != null) searchAnswered(emptyList())
            }
            is Event.DeviceLimit -> {
                busy.value = false
                if (place.value == Place.Chats) {
                    leaveForLogin()
                } else {
                    if (place.value == Place.Words) wordsError.value = event.message
                    if (place.value == Place.Setup) formError.value = event.message
                }
            }
            is Event.LoggedOut -> {
                ringing.value = null
                callPreview.value = null
                starting = null
                startingLocal = null
                outgoingCall = null
                callDevices = CallDevices()
                callDetail.value = null
                callArchive.value = null
                profileOf.value = null
                ownerProfileOf.value = null
                agentsOpen.value = false
                newMenu.value = false
                creatingType.value = null
                groupOpen.value = null
                invitationOpen.value = null
                foundOpen.value = null
                threadOpen.value = null
                topicsSheet.value = false
                chats.clear()
                list.clear()
                folders.clear()
                people.clear()
                messages.clear()
                talk.close()
                unreadCounts.clear()
                chosen.value = null
                me.value = null
                settings.clear()
                pendingLanguage = null
                if (place.value != Place.Welcome) {
                    val own = leaving
                    leaving = false
                    password.value = ""
                    formError.value = null
                    addressError.value = null
                    signingUp.value = false
                    busy.value = false
                    if (!own) username.value = ""
                    probeGen++
                    place.value = Place.Setup
                }
            }
            else -> Unit
        }
    }

    private fun closeCallDetail() {
        callDetail.value = null
        callArchive.value = null
        engine.callDetail(null)
    }

    private fun showQueuedSend(event: Event.Outbox) {
        val row = event.stored ?: return
        val command = event.command ?: return
        val kind = row.content_kind
        if (row.kind != 0 || kind == null) return
        val sentAt = row.server_saved_at ?: return
        val grouped = groups.info(row.chat)
        if (grouped != null && row.thread_seq == null && !groups.moderating(row.chat, row.topic, me.value)) {
            val slow = groups.setting(row.chat, row.topic).slow_mode ?: grouped.options?.slow_mode
            if (slow != null && slow > 0) groups.slowUntil[row.chat] = sentAt + slow * 1000L
        }
        if (kind !in setOf(CONTENT_TEXT, CONTENT_STICKER, CONTENT_REACTION, CONTENT_ANSWER)) return
        val shown =
            Shown(
                chat = row.chat,
                seq = row.seq,
                account = me.value,
                mine = true,
                content_kind = kind,
                encrypted = row.encrypted == true,
                sent_at = row.client_sent_at ?: sentAt,
                saved_at = sentAt,
                text = (command["text"] as? JsonPrimitive)?.contentOrNull,
                sticker = (command["sticker"] as? JsonPrimitive)?.contentOrNull,
                emoji = (command["emoji"] as? JsonPrimitive)?.contentOrNull,
                topic = row.topic,
                thread_seq = row.thread_seq,
            )
        list.message(shown, groupPreview(row.chat, row.topic, senderFirst(row.chat, true, me.value, kind, previewOf(shown))))
        if (place.value == Place.Test && chosen.value == row.chat) choose(row.chat)
    }

    private fun updateCallOutcome(
        chat: String,
        seq: Long,
        outcome: Int,
        status: CallArchiveStatus? = null,
    ) {
        list.callStatus(chat, seq, callLabel(outcome == 0))
        talk.callEnded(chat, seq, outcome, status)
    }

    private fun callEvent(event: ShownCallEvent) {
        val outcome = event.outcome
        if (event.kind == 4 && outcome != null) {
            updateCallOutcome(event.chat, event.call_seq, outcome)
        }
        ringing.value?.let {
            // An end or a decline stops the ring, and so does a join from this account's other device.
            val stops = event.kind == 4 || event.kind == 2 || (event.kind == 0 && event.mine)
            if (event.chat == it.chat && event.call_seq == it.seq && stops) {
                ringing.value = null
                if (callPreview.value?.incoming?.seq == it.seq && callPreview.value?.chat == it.chat) callPreview.value = null
            }
        }
        val joined = session.value ?: return
        if (event.chat != joined.chat || event.call_seq != joined.callSeq) {
            return
        }
        if (event.kind == 4) {
            engine.send(Command.LeaveCall(joined.chat))
        } else {
            joined.event(event)
        }
    }

    private fun call(output: Output) {
        when (output) {
            is Output.JoinCall -> {
                if (callDetail.value != null) closeCallDetail()
                session.value?.close()
                ringing.value = null
                callPreview.value = null
                val waiting = outgoingCall == output.chat
                outgoingCall = null
                val devices = callDevices
                callDevices = CallDevices()
                val degrees = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) (display?.rotation ?: 0) * 90 else 0
                session.value =
                    CallSession(applicationContext, engine, output.chat, output.call_seq, devices, waiting, degrees) { reason ->
                        runOnUiThread { happened.add(0, "Call closed: $reason") }
                    }.also { it.start() }
                window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            }
            is Output.LeaveCall -> {
                val joined = session.value?.takeIf { it.chat == output.chat } ?: return
                joined.close()
                session.value = null
                window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                if (place.value == Place.Chats) {
                    profileOf.value = null
                    ownerProfileOf.value = null
                    agentsOpen.value = false
                    newMenu.value = false
                    creatingType.value = null
                    groupOpen.value = null
                    invitationOpen.value = null
                    foundOpen.value = null
                    if (talk.chat != output.chat) openChat(output.chat)
                }
                pendingLanguage?.let(::switchLanguage)
            }
            else -> Unit
        }
    }

    /** Downloads a file the first time, and opens it in another app once it is here. */
    private fun fetch(file: FileInfo) {
        if (engine.readyAttachment(file) != null) {
            openAttachment(file)
        } else {
            opening[file.id] = file
            engine.fetchAttachment(file)
        }
    }

    private fun openAttachment(file: FileInfo) {
        val path = engine.readyAttachment(file) ?: return
        val uri = FileProvider.getUriForFile(this, "$packageName.files", path, file.name)
        val view = Intent(Intent.ACTION_VIEW).setDataAndType(uri, file.mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        try {
            startActivity(Intent.createChooser(view, getString(R.string.attachment_open)))
        } catch (_: ActivityNotFoundException) {
            android.widget.Toast.makeText(this, R.string.attachment_no_app, android.widget.Toast.LENGTH_SHORT).show()
        }
    }

    private fun size(bytes: Long): String =
        when {
            bytes >= 1 shl 20 -> String.format(Locale.ROOT, "%.1f MB", bytes / 1048576.0)
            bytes >= 1 shl 10 -> String.format(Locale.ROOT, "%.1f KB", bytes / 1024.0)
            else -> "$bytes B"
        }

    @Composable
    private fun FileRow(file: FileInfo) {
        val kind =
            when (file.kind) {
                3 -> "image"
                4 -> "music"
                5 -> "video"
                6 -> "doc"
                else -> "file"
            }
        val picture =
            remember(file.blurhash) {
                file.blurhash?.let { hash ->
                    val width = 32
                    val height = 32
                    Core.blurhash(hash, width, height)?.let { rgba ->
                        Bitmap
                            .createBitmap(width, height, Bitmap.Config.ARGB_8888)
                            .apply { copyPixelsFromBuffer(ByteBuffer.wrap(rgba)) }
                            .asImageBitmap()
                    }
                }
            }
        Row(
            Modifier.fillMaxWidth().clickable { fetch(file) }.padding(vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            picture?.let { Image(it, null, Modifier.size(40.dp)) }
            Column(Modifier.weight(1f)) {
                Text(file.name)
                val tags =
                    listOfNotNull(
                        file.title,
                        file.artist,
                        file.duration?.let { "%d:%02d".format(Locale.ROOT, it / 60000, it / 1000 % 60) },
                    )
                if (tags.isNotEmpty()) {
                    Text(tags.joinToString(" · "), style = MaterialTheme.typography.bodySmall)
                }
                val transfer by engine.attachmentTransfers.collectAsState()
                val state = transfer.downloads[file.id]?.let { "${it.done}/${it.total}" }
                Text("$kind, ${size(file.size)}${state?.let { ", $it" } ?: ""}", style = MaterialTheme.typography.bodySmall)
            }
            Text("Open")
        }
    }

    private fun has(permission: String) = checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    /** Asks for what is missing, then goes on whatever the answer, as a refused sense stays off. */
    private fun withPermissions(
        vararg names: String,
        then: () -> Unit,
    ) {
        if (names.all(::has)) {
            then()
        } else {
            granted = then
            asking.launch(arrayOf(*names))
        }
    }

    private fun callPermission(
        permission: String,
        on: Boolean,
        then: (Boolean) -> Unit,
    ) {
        val feature =
            if (permission == Manifest.permission.CAMERA) {
                PackageManager.FEATURE_CAMERA_ANY
            } else {
                PackageManager.FEATURE_MICROPHONE
            }
        if (on && packageManager.hasSystemFeature(feature)) withPermissions(permission) { then(has(permission)) } else then(false)
    }

    private fun callPeer(
        chat: String,
        incoming: String? = null,
    ): Pair<String?, String> {
        val account = incoming ?: list.rows.firstOrNull { it.id == chat }?.marks?.firstOrNull { it.account != me.value }?.account
        val person = account?.let { people[it] }
        return account to (person?.display_name?.takeIf { it.isNotBlank() } ?: person?.username ?: getString(R.string.call_title))
    }

    private fun startCall(chat: String) {
        if (outgoingCall == null && session.value == null) callPreview.value = CallPreview(chat)
    }

    private fun answer(call: Shown) {
        if (outgoingCall == null) callPreview.value = CallPreview(call.chat, call)
    }

    private fun joinFromPreview(preview: CallPreview) {
        if (callPreview.value !== preview) return
        val incoming = preview.incoming
        callPreview.value = null
        if (incoming != null && ringing.value?.let { it.chat == incoming.chat && it.seq == incoming.seq } != true) return
        callDevices = CallDevices(preview.microphone, preview.camera, preview.record || preview.recordingRequested)
        if (incoming == null) {
            outgoingCall = preview.chat
            starting = preview.chat
            engine.send(Command.StartCall(preview.chat, callDevices.camera, callDevices.microphone, record = callDevices.record))
        } else {
            ringing.value = null
            engine.send(Command.JoinCall(incoming.chat, incoming.seq, record = callDevices.record))
        }
    }

    private fun startOwnershipOffer(
        account: String,
        chats: List<OwnershipOfferChat>,
    ) {
        if (groups.sendingOffer) return
        groups.offerError = null
        groups.sendingOffer = true
        val tag = nextAccountTag++
        ownershipDraft = OwnershipDraft(account, chats, tag)
        engine.send(tag, Command.StartChat(account))
    }

    private fun sendOwnershipOffer(
        draft: OwnershipDraft,
        direct: String,
    ) {
        ownershipDraft = null
        val worker = engine
        worker.submit(
            Command.SendOwnershipOffer(direct, draft.account, draft.chats.map { it.chat }),
            finished = { event ->
                if (engine === worker) {
                    groups.sendingOffer = false
                    if (event.status.state == "succeeded") {
                        groupOpen.value = null
                        openChat(direct)
                    } else {
                        groups.offerError = event.failureCode() ?: "storage_io"
                    }
                }
            },
        )
    }

    /**
     * Someone else's page: Message opens your direct chat with them, or starts one, and the calls ring in
     * that chat, so they show only once it exists. Your own page has none.
     */
    private fun actionsOf(account: String): ProfileActions {
        if (account == me.value) return ProfileActions(null, null)
        val direct = list.rows.firstOrNull { it.type == 1 && it.marks.any { mark -> mark.account == account } }?.id
        return ProfileActions(
            onMessage = {
                profileOf.value = null
                ownerProfileOf.value = null
                when {
                    direct == null -> engine.send(Command.StartChat(account))
                    talk.chat != direct -> openChat(direct)
                }
            },
            onCall = direct?.let { chat -> { startCall(chat) } },
        )
    }

    private fun openChat(chat: String) {
        timesAnswer.value = null
        loadingOlder = false
        threadOpen.value = null
        topicsSheet.value = false
        topicPage.value = null
        newTopic.value = null
        // A chat with topics opens on its topic list, as the author chose.
        groups.topicOpen.remove(chat)
        talk.open(chat)
        engine.pendingActions.value.values.forEach { talk.outbox(it, me.value) }
        engine.send(Command.OpenChat(chat))
        // A group's members, for names in its lines and its @ suggestions.
        if (groups.isGroupish(chat) && groups.members[chat] == null) engine.send(Command.Members(chat))
    }

    private fun pointer(bubble: Bubble) = talk.replyPointer(bubble)

    @Composable
    private fun OpenedChat() {
        val chat = talk.chat ?: return
        if (groups.info(chat)?.topicsOn == true && groups.topicOpen[chat] == null) TopicListView(chat) else ChatView(chat, null)
        val thread = threadOpen.value
        if (thread != null && groups.isGroupish(chat)) {
            // A thread opens as a sheet over the chat, covering most of the screen, chosen by the author.
            val dark = isDark()
            Box(
                Modifier
                    .fillMaxSize()
                    .background(androidx.compose.ui.graphics.Color(0x66000000))
                    .clickable(
                        remember { androidx.compose.foundation.interaction.MutableInteractionSource() },
                        null,
                    ) { threadOpen.value = null },
            ) {
                // Drag its head up for the whole screen, and down to close, as the design draws it.
                val fullState = remember(thread) { mutableStateOf(false) }
                val pullState = remember(thread) { mutableStateOf(0f) }
                val full = fullState.value
                val far = with(androidx.compose.ui.platform.LocalDensity.current) { 120.dp.toPx() }
                Box(
                    Modifier
                        .fillMaxSize()
                        .windowInsetsPadding(WindowInsets.statusBars)
                        .padding(top = if (full) 0.dp else 70.dp)
                        .graphicsLayer { translationY = pullState.value.coerceAtLeast(0f) }
                        .clip(RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp))
                        .background(ink().page)
                        .clickable(remember { androidx.compose.foundation.interaction.MutableInteractionSource() }, null) {}
                        .pointerInput(thread) {
                            detectVerticalDragGestures(
                                onDragEnd = {
                                    val pull = pullState.value
                                    if (pull > far && !fullState.value) {
                                        threadOpen.value = null
                                    } else if (pull > far / 2 && fullState.value) {
                                        fullState.value = false
                                    } else if (pull < -far / 2) {
                                        fullState.value = true
                                    }
                                    pullState.value = 0f
                                },
                                onDragCancel = { pullState.value = 0f },
                            ) { change, amount ->
                                change.consume()
                                pullState.value += amount
                            }
                        },
                ) {
                    androidx.compose.runtime.key(thread, dark) { ChatView(chat, thread) }
                }
            }
        }
        if (topicsSheet.value) TopicsSheet(chat, ink(), { newTopic.value = chat }) { topicsSheet.value = false }
        newTopic.value?.takeIf { it == chat }?.let {
            NewTopicPage(chat, { newTopic.value = null }) { id ->
                newTopic.value = null
                topicsSheet.value = false
                groups.topicOpen[chat] = id
            }
        }
        topicPage.value?.takeIf { it.first == chat }?.let { (_, topic) ->
            TopicPage(
                chat,
                topic,
                people,
                onBack = { topicPage.value = null },
                onRemoved = {
                    topicPage.value = null
                    groups.topicOpen.remove(chat)
                },
                onProfile = { profileOf.value = it },
            )
        }
        RulesOnce(chat)
    }

    /**
     * Rules shown once on this device, in a sheet with OK: the group's when it first opens, then the open
     * topic's when it first opens, General's too.
     */
    @Composable
    private fun RulesOnce(chat: String) {
        if (!groups.isGroupish(chat)) return
        val context = androidx.compose.ui.platform.LocalContext.current
        val account = me.value
        val savedRules by engine.rulesSeen.collectAsState()
        val groupRules = groups.profiles[chat]?.rules?.takeIf { it.isNotBlank() }
        val open = groups.topicOpen[chat]
        val topicRules = open?.let { groups.topicProfile(chat, it)?.rules?.takeIf { rules -> rules.isNotBlank() } }
        val (key, rules) =
            when {
                groupRules != null && RulesSeen(chat, null) !in savedRules && "$chat " !in rulesSeen &&
                    !rulesShown(context, account, chat, null) -> "$chat " to groupRules
                open != null && topicRules != null && RulesSeen(chat, wireTopic(open)) !in savedRules &&
                    "$chat $open" !in rulesSeen && !rulesShown(context, account, chat, open) ->
                    "$chat $open" to topicRules
                else -> return
            }
        val topic = key.substringAfter(' ').takeIf { key != "$chat " }
        val name = if (topic == null) groups.name(chat).orEmpty() else topicName(groups, chat, topic)
        RulesSheet(getString(R.string.topic_rules_of, name), rules) {
            rulesSeen.add(key)
            markRulesShown(context, account, chat, topic)
        }
    }

    /**
     * A group's or channel's topics as a list, its header the group's: tapping it opens the group's page,
     * and a pencil for those who manage topics opens the Topics sheet. A search hit opens its topic.
     */
    @Composable
    private fun TopicListView(chat: String) {
        val row = list.rows.firstOrNull { it.id == chat }
        val saved = getString(R.string.saved_messages)
        val title = row?.let { label(it, people, saved) }.orEmpty()
        val info = groups.info(chat)
        val ink = ink()
        val link = linkState.value
        BackHandler { talk.close() }
        Bars(ink.page, isDark())
        val seeking = talk.seeking
        androidx.compose.runtime.LaunchedEffect(seeking, talk.bubbles.size, talk.pagesLoaded) {
            if (seeking == null || !talk.paged) return@LaunchedEffect
            val found = talk.bySeq(seeking)
            if (found != null) {
                groups.topicOpen[chat] = (found.thread?.let { talk.bySeq(it) } ?: found).topic.orEmpty()
            } else if (talk.hasOlder && !loadingOlder) {
                loadingOlder = true
                engine.send(Command.LoadOlder(chat))
            } else if (!talk.hasOlder) {
                talk.seeking = null
                val request = engine.scripts.navigation.value
                if (request?.chat == chat && request.seq == seeking) engine.scripts.navigated(request.id, "no_message")
            }
        }
        Column(
            Modifier
                .fillMaxSize()
                .background(ink.page)
                .windowInsetsPadding(WindowInsets.statusBars)
                .windowInsetsPadding(WindowInsets.navigationBars),
        ) {
            GroupBar(
                title,
                chat,
                if (link != Link.Connected) statusText(link) else info?.memberCount?.let { memberCountText(info.type, it) },
                false,
                (info?.requestCount ?: 0) > 0 && groups.mayAdd(chat),
                ink,
                { talk.close() },
                { groupOpen.value = chat to GroupSub.Requests },
                { groupOpen.value = chat to GroupSub.Page },
                end =
                    if (groups.managing(chat)) {
                        {
                            IconButton(
                                getString(R.string.group_topics_title),
                                { topicsSheet.value = true },
                                44.dp,
                            ) { Glyph(GroupGlyphs.pencil, ink.text) }
                        }
                    } else {
                        null
                    },
            )
            TopicRows(chat, talk.bubbles.toList(), me.value, people, ::previewOfBubble, ink, Modifier.weight(1f)) { topic ->
                groups.topicOpen[chat] = topic
            }
        }
    }

    /** Where a send goes: a thread's message's topic, or the open topic while topics are on. */
    private fun placeTopic(
        chat: String,
        thread: Long?,
    ): String? =
        when {
            thread != null -> talk.bySeq(thread)?.topic
            groups.info(chat)?.topicsOn == true -> groups.topicOpen[chat]?.ifEmpty { null }
            else -> null
        }

    /** The open chat's main list, or one of its threads. */
    @Composable
    private fun ScriptNavigationEffect(mayNavigate: Boolean) {
        val worker = engine
        val navigation by worker.scripts.navigation.collectAsState()
        val visible = foreground.value && mayNavigate && place.value == Place.Chats
        androidx.compose.runtime.DisposableEffect(worker, visible) {
            worker.scripts.visible(visible)
            onDispose { worker.scripts.visible(false) }
        }
        androidx.compose.runtime.LaunchedEffect(worker, navigation?.id, visible) {
            val target = navigation ?: return@LaunchedEffect
            if (!visible) return@LaunchedEffect
            profileOf.value = null
            ownerProfileOf.value = null
            if (target.place == "search") {
                talk.close()
                scriptSearchPage = target
                return@LaunchedEffect
            }
            val chat = target.chat
            if (chat == null || list.rows.none { it.id == chat }) {
                worker.scripts.navigated(target.id, "no_chat")
                return@LaunchedEffect
            }
            openChat(chat)
            if (target.seq == null) {
                worker.scripts.navigated(target.id, null)
            } else {
                talk.seeking = target.seq
            }
        }
        val target = navigation
        val found = target?.seq?.let(talk::bySeq)
        androidx.compose.runtime.LaunchedEffect(worker, target?.id, talk.chat, found?.thread) {
            if (target?.chat != talk.chat || !visible) return@LaunchedEffect
            if (found?.thread != null && threadOpen.value != found.thread) {
                threadOpen.value = found.thread
                talk.seeking = target?.seq
            }
        }
    }

    @Composable
    private fun ChatView(
        chat: String,
        thread: Long?,
    ) {
        val row = list.rows.firstOrNull { it.id == chat }
        val saved = getString(R.string.saved_messages)
        val info = groups.info(chat)
        val agent =
            row?.takeIf { it.type == 1 }?.marks?.firstOrNull { it.account != me.value }?.account
                ?.takeIf { profiles.isAgent(it) }
        val ownsAgent = agent != null && me.value != null && profiles.shown[agent]?.owner == me.value
        androidx.compose.runtime.LaunchedEffect(agent) { agent?.let(profiles::open) }
        ChatScreen(
            talk = talk,
            title = row?.let { label(it, people, saved) }.orEmpty(),
            link = linkState.value,
            type = row?.type ?: 1,
            me = me.value,
            people = people,
            marks = row?.marks ?: emptyList(),
            times = timesAnswer.value,
            onBack = {
                when {
                    thread != null -> threadOpen.value = null
                    // Back from a topic goes to the topics.
                    info?.topicsOn == true -> groups.topicOpen.remove(chat)
                    else -> talk.close()
                }
            },
            onSend = { text, reply, saved ->
                engine.submit(
                    Command.SendText(
                        chat,
                        text,
                        reply?.let(::pointer),
                        topic = placeTopic(chat, thread),
                        thread = thread,
                        mentions = mentionsIn(chat, text),
                    ),
                    saved = saved,
                )
            },
            onEdit = { bubble, text, saved -> engine.submit(Command.Edit(chat, pointer(bubble), text), saved = saved) },
            onDelete = { list ->
                for (bubble in list) engine.send(Command.Delete(chat, pointer(bubble), bubble.files.map { it.id }))
            },
            onTimes = { seq ->
                timesAnswer.value = TimesAnswer(seq, null)
                engine.send(Command.Times(chat, seq))
            },
            onMoreTimes = {
                timesAnswer.value?.let { shown ->
                    val last = shown.member_list?.lastOrNull()?.account
                    if (last != null && shown.more && !shown.asking) {
                        timesAnswer.value = shown.copy(asking = true)
                        engine.send(Command.Times(chat, shown.seq, last))
                    }
                }
            },
            onOlder = {
                if (!loadingOlder) {
                    loadingOlder = true
                    engine.send(Command.LoadOlder(chat))
                }
            },
            onSeen = { seq -> engine.send(Command.Seen(chat, seq, if (thread != null) null else placeTopic(chat, null), thread)) },
            onDraft = { text ->
                talk.keep(chat, text)
                engine.send(Command.Draft(chat, text))
            },
            attachments = engine,
            attachmentPlace = AttachmentPlace(chat, placeTopic(chat, thread), thread, null),
            foreground = foreground.value,
            onOpenAttachment = ::openAttachment,
            onCallDetail = { seq, play ->
                playCallOnOpen = play
                callArchive.value = null
                callDetail.value = chat to seq
                engine.callDetail(chat, seq)
            },
            onGraph = { seq, graph, dark -> engine.graphImage(chat, seq, graph, dark) },
            stickers =
                Stickers(
                    packs = stickerPacks.value,
                    file = { id ->
                        // Read so a sticker that arrives draws itself.
                        stickersKept[id]
                        val file = engine.stickerFile(id)
                        if (file.exists()) {
                            file
                        } else {
                            engine.sticker(id)
                            null
                        }
                    },
                    gone = { id ->
                        val packs = stickerPacks.value
                        stickersGone[id] == true || (packs != null && packs.none { pack -> pack.sticker_list.any { it.id == id } })
                    },
                    recent = recentStickers(),
                ),
            onStickers = { engine.send(Command.Stickers) },
            reactions = Reactions(groups = emojiGroups.value, recent = recentReactions()),
            onEmoji = { if (emojiGroups.value == null) engine.send(Command.Emoji) },
            onReact = { bubble, emoji ->
                engine.send(Command.SendReaction(chat, emoji, pointer(bubble)))
                recentReaction(emoji)
            },
            onUnreact = { reaction ->
                engine.send(Command.Delete(chat, Pointer(seq = reaction.seq, local = reaction.local, queued = reaction.queued)))
            },
            onSticker = { id, reply ->
                engine.send(Command.SendSticker(chat, id, reply?.let(::pointer), placeTopic(chat, thread), thread))
                recentSticker(id)
            },
            onAnswer = { question, answer, editing ->
                val tree = question.question
                if (tree != null) {
                    if (editing != null) {
                        engine.send(Command.EditAnswer(chat, pointer(editing), tree, answer))
                    } else {
                        engine.send(Command.SendAnswer(chat, tree, answer))
                    }
                }
            },
            wouldLeave = { bubble -> wouldLeave(chat, bubble) },
            onAccept = { bubble ->
                val seq = bubble.seq
                val suggestion = bubble.suggestion
                if (seq != null && suggestion != null) {
                    val command = Command.AcceptSuggestion(chat, seq, suggestion)
                    if (suggestion.createChat == null) {
                        talk.answering(seq, accepting = true)
                        engine.send(command)
                    } else if (ownsAgent && seq !in talk.pendingChatSuggestions) {
                        talk.pendingChatSuggestions[seq] = engine.submit(command) to OutboxStatus("queued")
                        talk.refusals.remove(seq)
                    }
                }
            },
            onDecline = { bubble ->
                bubble.seq?.let { seq ->
                    talk.answering(seq, accepting = false)
                    engine.send(Command.DeclineSuggestion(chat, seq))
                }
            },
            onFolder = { name ->
                val wanted = Core.fold(name)
                folders.shown?.folders?.firstOrNull { folder -> folder.name?.let { Core.fold(it) == wanted } == true }?.let {
                    folders.tab = it.id
                    talk.close()
                }
            },
            onSuggestedChat = ::openChat,
            onProfile = { profileOf.value = it },
            scriptAgent = agent,
            scriptOwner = ownsAgent,
            scriptChatName = { target ->
                list.rows.firstOrNull { it.id == target }?.let { destination ->
                    val name = label(destination, people, saved)
                    val account = destination.takeIf { it.type == 1 }?.marks?.firstOrNull { it.account != me.value }
                    val username = account?.let { people[it.account]?.username }
                    if (username.isNullOrEmpty() || name == username) name else "$name · ${"@$username".isolateName()}"
                }
            },
            onSeekFinished = { seq, found ->
                val request = engine.scripts.navigation.value
                if (request?.chat == chat && request.seq == seq &&
                    (found || talk.bySeq(seq)?.thread == null || thread != null)
                ) {
                    engine.scripts.navigated(request.id, if (found) null else "no_message")
                }
            },
            group =
                info?.let {
                    GroupView(
                        chat = chat,
                        type = it.type,
                        thread = thread,
                        onPage = { groupOpen.value = chat to GroupSub.Page },
                        onRequests = { groupOpen.value = chat to GroupSub.Requests },
                        onThread = { seq -> threadOpen.value = seq },
                        onTyping = { on -> engine.send(Command.Typing(chat, on, placeTopic(chat, thread), thread)) },
                        onTopics = { topicsSheet.value = true },
                        onTopicPage = { topicPage.value = chat to (groups.topicOpen[chat] ?: "") },
                    )
                },
        )
    }

    /**
     * Whether accepting a move takes `chat` out of a folder besides All: one other than the folder core
     * will choose, found by its name folded as core folds it, the first in tab order.
     */
    private fun wouldLeave(
        chat: String,
        bubble: Bubble,
    ): Boolean {
        val name = bubble.suggestion?.folder?.name ?: return false
        val list = folders.shown?.folders ?: return false
        val wanted = Core.fold(name)
        val target = list.indexOfFirst { folder -> folder.name?.let { Core.fold(it) == wanted } == true }
        return list.withIndex().any { (at, folder) -> at != target && folder.name != null && folder.chat_list?.contains(chat) == true }
    }

    private fun choose(chat: String) {
        chosen.value = chat
        messages.clear()
        engine.send(Command.OpenChat(chat))
    }

    @Composable
    private fun Bare() {
        val username = remember { mutableStateOf("") }
        val password = remember { mutableStateOf("") }
        val restore = remember { mutableStateOf("") }
        val other = remember { mutableStateOf("") }
        val text = remember { mutableStateOf("") }
        Column(
            Modifier.safeDrawingPadding().padding(12.dp).verticalScroll(rememberScrollState()),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(server.value, { server.value = it }, Modifier.weight(1f), label = { Text("Server") })
                Button({
                    engine.use(server.value) { reach -> runOnUiThread { serverFine.value = reach == Reach.Answers } }
                }) { Text("Use") }
            }
            serverFine.value?.let { Text(if (it) "Server answers" else "Not a keryx server") }
            OutlinedTextField(
                username.value,
                { username.value = it },
                Modifier.fillMaxWidth(),
                label = { Text("Username") },
                singleLine = true,
            )
            OutlinedTextField(
                password.value,
                { password.value = it },
                Modifier.fillMaxWidth(),
                label = { Text("Password") },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button({ engine.send(Command.SignUp(username.value.trim().lowercase(), password.value)) }) { Text("Sign up") }
                Button({ engine.send(Command.LogIn(username.value.trim().lowercase(), password.value)) }) { Text("Log in") }
                Button({ engine.send(Command.LogOut) }) { Text("Log out") }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button({ engine.send(Command.GenerateWords(12)) }) { Text("New words") }
                words.value?.let { shown -> Button({ engine.send(Command.SetWords(shown)) }) { Text("Set them") } }
            }
            words.value?.let { Text(it) }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(restore.value, { restore.value = it }, Modifier.weight(1f), label = { Text("Words to restore") })
                Button({ engine.send(Command.Restore(restore.value.trim())) }) { Text("Restore") }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(other.value, { other.value = it }, Modifier.weight(1f), label = { Text("Chat with username") })
                Button({
                    lookingFor = other.value.trim().lowercase()
                    engine.send(Command.Search(other.value.trim()))
                }) { Text("Start") }
            }
            Text("Chats", style = MaterialTheme.typography.titleMedium)
            for (chat in chats) {
                val mark = if (chat.chat == chosen.value) "▶ " else ""
                val name = if (chat.type == 0) "Saved messages" else chat.chat
                val count = unreadCounts[chat.chat]?.let { " ($it)" } ?: ""
                Text(
                    "$mark$name$count",
                    Modifier.fillMaxWidth().clickable { choose(chat.chat) }.padding(vertical = 4.dp),
                )
            }
            chosen.value?.let { chat ->
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(text.value, { text.value = it }, Modifier.weight(1f), label = { Text("Message") })
                    Button({
                        val savedText = text.value
                        engine.submit(Command.SendText(chat, savedText)) { if (it && text.value == savedText) text.value = "" }
                    }) { Text("Send") }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button({
                        picking = chat to text.value
                        text.value = ""
                        picker.launch(arrayOf("*/*"))
                    }) { Text("File") }
                }
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button({ startCall(chat) }) { Text(getString(R.string.call_title)) }
                }
                for (message in messages) {
                    val who = if (message.mine) "me" else "them"
                    val shown =
                        message.call?.let { callLabel(message.call_outcome == 0) }
                            ?: message.text
                            ?: if (message.files.isNotEmpty()) "" else "(${message.problem ?: "no key"})"
                    Text("${message.seq} $who: $shown")
                    for (file in message.files) {
                        FileRow(file)
                    }
                }
            }
            Text("What happened", style = MaterialTheme.typography.titleMedium)
            for (line in happened) {
                Text(line, style = MaterialTheme.typography.bodySmall)
            }
        }
    }
}

/** The most stickers `recent.stickers` keeps, as core's `RECENT_STICKERS`. */
private const val RECENT_STICKERS = 20

/** The most emoji `recent.reactions` keeps, as core's `RECENT_REACTIONS`. */
private const val RECENT_REACTIONS = 8
