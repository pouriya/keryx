// core's own inputs, outputs, commands and events, as they cross JNI in JSON. Kept in step with
// core/src/client.rs and core/src/protocol.rs by hand, as android/AGENTS.md chose. Numbers that are
// u64 or i64 in Rust are Long here, and kinds and modes are the schema's numbers.

package io.github.pouriya.keryx

import kotlinx.serialization.KSerializer
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.builtins.serializer
import kotlinx.serialization.descriptors.SerialDescriptor
import kotlinx.serialization.descriptors.buildClassSerialDescriptor
import kotlinx.serialization.descriptors.element
import kotlinx.serialization.encoding.Decoder
import kotlinx.serialization.encoding.Encoder
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonDecoder
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonEncoder
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import kotlinx.serialization.json.put

val wire =
    Json {
        classDiscriminator = "type"
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

/** Bytes as core's `serde_bytes` writes them in JSON: an array of numbers from 0 to 255. */
object Octets : KSerializer<ByteArray> {
    private val list = ListSerializer(Int.serializer())
    override val descriptor: SerialDescriptor = list.descriptor

    override fun serialize(
        encoder: Encoder,
        value: ByteArray,
    ) = encoder.encodeSerializableValue(list, value.map { it.toInt() and 0xff })

    override fun deserialize(decoder: Decoder): ByteArray = decoder.decodeSerializableValue(list).map { it.toByte() }.toByteArray()
}

@Serializable
data class Platform(
    val platform: Long,
    val os: String,
    val os_version: String,
    val web_platform: String? = null,
    val web_platform_version: String? = null,
)

@Serializable
data class CaptchaAnswer(
    val id: String,
    val answer: String,
)

/** A stored message by its sequence id, or one of this client's still waiting by its local id. */
@Serializable(with = PointerShape::class)
data class Pointer(
    val seq: Long? = null,
    val local: Long? = null,
    val queued: String? = null,
)

/** Core's pointer is a Rust enum, so its JSON holds exactly one of the two keys. */
object PointerShape : KSerializer<Pointer> {
    override val descriptor: SerialDescriptor =
        buildClassSerialDescriptor("Pointer") {
            element<Long?>("seq")
            element<Long?>("local")
            element<String?>("queued")
        }

    override fun serialize(
        encoder: Encoder,
        value: Pointer,
    ) = (encoder as JsonEncoder).encodeJsonElement(
        buildJsonObject {
            value.seq?.let { put("seq", it) }
            value.local?.let { put("local", it) }
            value.queued?.let { put("queued", it) }
        },
    )

    override fun deserialize(decoder: Decoder): Pointer {
        val shape = (decoder as JsonDecoder).decodeJsonElement().jsonObject
        return Pointer(
            shape["seq"]?.jsonPrimitive?.long,
            shape["local"]?.jsonPrimitive?.long,
            shape["queued"]?.jsonPrimitive?.contentOrNull,
        )
    }
}

/** An action proposed to an account in chat. */
@Serializable(with = SuggestionShape::class)
data class Suggestion(
    val folder: FolderSuggestion? = null,
    val createChat: CreateChatSuggestion? = null,
)

/** The folder a chat goes in. `move` also takes it out of every other folder but All. */
@Serializable
data class FolderSuggestion(
    val name: String,
    val move: Boolean,
)

@Serializable
data class CreateChatSuggestion(
    val chat_type: Int,
    val username: String,
    val name: String? = null,
    val bio: String? = null,
    val link_list: List<ProfileLink> = emptyList(),
    val rules: String? = null,
    val topics: Boolean? = null,
    val findable: Boolean = false,
    val options: ChatOptions = ChatOptions(),
)

object SuggestionShape : KSerializer<Suggestion> {
    override val descriptor: SerialDescriptor =
        buildClassSerialDescriptor("Suggestion") {
            element<FolderSuggestion?>("folder")
            element<CreateChatSuggestion?>("create_chat")
        }

    override fun serialize(
        encoder: Encoder,
        value: Suggestion,
    ) = (encoder as JsonEncoder).encodeJsonElement(
        value.folder?.let { folder ->
            buildJsonObject { put("folder", wire.encodeToJsonElement(FolderSuggestion.serializer(), folder)) }
        } ?: value.createChat?.let { chat ->
            buildJsonObject { put("create_chat", wire.encodeToJsonElement(CreateChatSuggestion.serializer(), chat)) }
        } ?: JsonPrimitive("unknown"),
    )

    override fun deserialize(decoder: Decoder): Suggestion {
        val action = (decoder as JsonDecoder).decodeJsonElement() as? JsonObject ?: return Suggestion()
        return Suggestion(
            folder = action["folder"]?.let { wire.decodeFromJsonElement(FolderSuggestion.serializer(), it) },
            createChat = action["create_chat"]?.let { wire.decodeFromJsonElement(CreateChatSuggestion.serializer(), it) },
        )
    }
}

/** One account's accepting or declining a suggestion: `created` and `left` only when it accepted. */
@Serializable
data class Ack(
    val suggestion: Long,
    val accepted: Boolean,
    val created: Boolean? = null,
    val left: Int? = null,
    val chat: String? = null,
)

@Serializable
sealed interface Command {
    @Serializable
    @SerialName("sign_up")
    data class SignUp(
        val username: String,
        val password: String,
        val display_name: String? = null,
        val captcha: CaptchaAnswer? = null,
    ) : Command

    @Serializable
    @SerialName("log_in")
    data class LogIn(
        val username: String,
        val password: String,
        val captcha: CaptchaAnswer? = null,
    ) : Command

    @Serializable
    @SerialName("captcha")
    data object Captcha : Command

    @Serializable
    @SerialName("setup")
    data class Setup(
        val token: String,
        val password: String,
        val captcha: CaptchaAnswer? = null,
    ) : Command

    @Serializable
    @SerialName("generate_words")
    data class GenerateWords(
        val count: Int,
    ) : Command

    @Serializable
    @SerialName("set_words")
    data class SetWords(
        val words: String,
    ) : Command

    @Serializable
    @SerialName("restore")
    data class Restore(
        val words: String,
    ) : Command

    @Serializable
    @SerialName("chat_list")
    data object ChatList : Command

    @Serializable
    @SerialName("open_chat")
    data class OpenChat(
        val chat: String,
    ) : Command

    @Serializable
    @SerialName("load_older")
    data class LoadOlder(
        val chat: String,
    ) : Command

    @Serializable
    @SerialName("start_chat")
    data class StartChat(
        val account: String,
    ) : Command

    @Serializable
    @SerialName("search")
    data class Search(
        val text: String,
    ) : Command

    /** Looks through this phone's archive for messages holding `text`, a page of hits at a time. */
    @Serializable
    @SerialName("search_messages")
    data class SearchMessages(
        val text: String,
    ) : Command

    /** The next page of the search under way. */
    @Serializable
    @SerialName("search_older")
    data object SearchOlder : Command

    @Serializable
    @SerialName("send_text")
    data class SendText(
        val chat: String,
        val text: String,
        val reply: Pointer? = null,
        /** A group's or channel's topic, none for General. */
        val topic: String? = null,
        /** The main-list message whose thread this goes in. */
        val thread: Long? = null,
        /** The members the text names as `@username`, kept inside the encryption. */
        val mentions: List<String> = emptyList(),
    ) : Command

    @Serializable
    @SerialName("send_script_text")
    data class SendScriptText(
        val chat: String,
        val text: String,
        val reply: Pointer? = null,
        val topic: String? = null,
        val thread: Long? = null,
        val mentions: List<String> = emptyList(),
    ) : Command

    @Serializable
    @SerialName("send_script_result")
    data class SendScriptResult(val chat: String, val result: ScriptResult) : Command

    @Serializable
    @SerialName("script_claim")
    data class ClaimScript(val chat: String, val seq: Long, val action: ScriptClaimAction) : Command

    @Serializable
    @SerialName("script_claim_status")
    data class ScriptClaimStatus(val chat: String, val seq: Long) : Command

    /** Keeps this chat's draft, or clears it with none. Best effort: nothing waits to be sent. */
    @Serializable
    @SerialName("draft")
    data class Draft(
        val chat: String,
        val draft: DraftText? = null,
    ) : Command

    /** A new folder's id from the server, answered as `Event.FolderId`. It saves nothing. */
    @Serializable
    @SerialName("folder_id")
    data object FolderId : Command

    /** The whole arrangement of folders, with plain names, in tab order, saved as one change. */
    @Serializable
    @SerialName("folders")
    data class Folders(
        val folder_list: List<Folder>,
        val default: String,
    ) : Command

    /** When each other member received and saw one message, answered as `Event.Times`, a page at a time. */
    @Serializable
    @SerialName("times")
    data class Times(
        val chat: String,
        val seq: Long,
        val after: String? = null,
    ) : Command

    /** One file, or up to 20 images and videos as a bundle, with an optional caption. */
    @Serializable
    @SerialName("send_files")
    data class SendFiles(
        val chat: String,
        val files: List<FileSpec>,
        val text: String? = null,
        val topic: String? = null,
        val thread: Long? = null,
        val reply: Pointer? = null,
    ) : Command

    @Serializable
    @SerialName("send_attachments")
    data class SendAttachments(
        val chat: String,
        val files: List<UploadSource>,
        val text: String?,
        val topic: String?,
        val thread: Long?,
        val reply: Pointer?,
        val batch: String?,
    ) : Command

    @Serializable
    @SerialName("send_files_retained")
    data class SendFilesRetained(
        val chat: String,
        val files: List<FileSpec>,
        val text: String?,
        val topic: String?,
        val thread: Long?,
        val reply: Pointer?,
    ) : Command

    @Serializable
    @SerialName("resume_upload")
    data class ResumeUpload(val handle: Long, val checkpoint: String) : Command

    @Serializable
    @SerialName("match_files")
    data class MatchFiles(val handle: Long, val chat: String, val files: List<String>, val rows: List<MessageFrame>) : Command

    /** Fetches a shown file into `handle`. The ffi puts the file's key back in. */
    @Serializable
    @SerialName("download")
    data class Download(
        val file: FileInfo,
        val handle: Long,
    ) : Command

    @Serializable
    @SerialName("download_retained")
    data class DownloadRetained(val file: FileInfo, val handle: Long) : Command

    @Serializable
    @SerialName("resume_download")
    data class ResumeDownload(val handle: Long, val checkpoint: String, val done: Long) : Command

    @Serializable
    @SerialName("edit")
    data class Edit(
        val chat: String,
        val target: Pointer,
        val text: String,
    ) : Command

    @Serializable
    @SerialName("delete")
    data class Delete(
        val chat: String,
        val target: Pointer,
        val remove: List<String> = emptyList(),
    ) : Command

    @Serializable
    @SerialName("seen")
    data class Seen(
        val chat: String,
        val up_to_seq: Long,
        val topic: String? = null,
        val thread: Long? = null,
    ) : Command

    @Serializable
    @SerialName("typing")
    data class Typing(
        val chat: String,
        val on: Boolean,
        val topic: String? = null,
        val thread: Long? = null,
    ) : Command

    @Serializable
    @SerialName("devices")
    data object Devices : Command

    @Serializable
    @SerialName("terminate")
    data class Terminate(
        val device: String,
        val words: String,
    ) : Command

    @Serializable
    @SerialName("log_out")
    data object LogOut : Command

    @Serializable
    @SerialName("network_back")
    data object NetworkBack : Command

    @Serializable
    @SerialName("start_call")
    data class StartCall(
        val chat: String,
        val video: Boolean,
        val voice: Boolean,
        val record: Boolean = false,
    ) : Command

    @Serializable
    @SerialName("decline_call")
    data class DeclineCall(
        val chat: String,
        val call_seq: Long,
    ) : Command

    @Serializable
    @SerialName("join_call")
    data class JoinCall(
        val chat: String,
        val call_seq: Long,
        val record: Boolean = false,
    ) : Command

    @Serializable
    @SerialName("leave_call")
    data class LeaveCall(
        val chat: String,
    ) : Command

    @Serializable
    @SerialName("open_call_archive")
    data class OpenCallArchive(
        val chat: String,
        val call_seq: Long,
        val call_list: List<CallRow>,
    ) : Command

    @Serializable
    @SerialName("close_call_archive")
    data object CloseCallArchive : Command

    @Serializable
    @SerialName("call_text")
    data class CallText(
        val chat: String,
        val call_seq: Long,
        val text: String,
    ) : Command

    /** One of the server's stickers, sealed so the server never sees which. */
    @Serializable
    @SerialName("send_sticker")
    data class SendSticker(
        val chat: String,
        val sticker: String,
        val reply: Pointer? = null,
        val topic: String? = null,
        val thread: Long? = null,
    ) : Command

    /** One emoji on the message at `on`, refused by core as `bad_emoji` unless the `emojis` crate knows it. */
    @Serializable
    @SerialName("send_reaction")
    data class SendReaction(
        val chat: String,
        val emoji: String,
        val on: Pointer,
    ) : Command

    /** Every emoji a reaction can be, by group, answered as `Event.Emoji`. */
    @Serializable
    @SerialName("emoji")
    data object Emoji : Command

    /** This account's answer, checked by core against the question as shown. */
    @Serializable
    @SerialName("send_answer")
    data class SendAnswer(
        val chat: String,
        val question: Question,
        val answer: Answer,
    ) : Command

    /** Replaces this account's answer, checked the same way. */
    @Serializable
    @SerialName("edit_answer")
    data class EditAnswer(
        val chat: String,
        val target: Pointer,
        val question: Question,
        val answer: Answer,
    ) : Command

    /** Applies the action in the suggestion, then acknowledges the outcome in its chat. */
    @Serializable
    @SerialName("accept_suggestion")
    data class AcceptSuggestion(
        val chat: String,
        val seq: Long,
        val suggestion: Suggestion,
    ) : Command

    /** Declines the suggestion at `seq`: the ack alone. */
    @Serializable
    @SerialName("decline_suggestion")
    data class DeclineSuggestion(
        val chat: String,
        val seq: Long,
    ) : Command

    /** The app came on screen or left it. Core keeps it and sends it on every connection. */
    @Serializable
    @SerialName("in_app")
    data class InApp(
        val in_app: Boolean,
    ) : Command

    /** Someone's presence, asked once, for a person sharing no chat: answered as `Event.Presence`. */
    @Serializable
    @SerialName("presence_of")
    data class PresenceOf(
        val account: String,
    ) : Command

    /** Changes this account's settings, shown at once as `Event.Kv` and kept until the server takes it. */
    @Serializable
    @SerialName("kv")
    data class Kv(
        val set: List<Setting> = emptyList(),
        val remove: List<String> = emptyList(),
    ) : Command

    /** The server's sticker packs, answered as `Event.Stickers`. */
    @Serializable
    @SerialName("stickers")
    data object Stickers : Command

    /** One sticker's WebP, answered as `Event.StickerImage`. */
    @Serializable
    @SerialName("sticker_image")
    data class StickerImage(
        val sticker: String,
    ) : Command

    /** An account's profile, answered as `Event.Profile`: at once, and again once the server's opens. */
    @Serializable
    @SerialName("profile")
    data class Profile(
        val account: String,
    ) : Command

    /** The photo a shown profile names, opened, answered as `Event.Photo`. */
    @Serializable
    @SerialName("photo")
    data class Photo(
        val account: String,
    ) : Command

    /** This account's bio and links, keeping its photo. A new photo goes through `Engine.setPhoto`. */
    @Serializable
    @SerialName("save_profile")
    data class SaveProfile(
        val bio: String? = null,
        val link_list: List<ProfileLink> = emptyList(),
    ) : Command

    @Serializable
    @SerialName("remove_photo")
    data object RemovePhoto : Command

    /** This account's display name, username or both. A new username needs the password. */
    @Serializable
    @SerialName("set_names")
    data class SetNames(
        val display_name: String? = null,
        val username: String? = null,
        val password: String? = null,
    ) : Command

    @Serializable
    @SerialName("agents")
    data object Agents : Command

    @Serializable
    @SerialName("create_agent")
    class CreateAgent(
        val username: String,
        val display_name: String,
        val permission_list: List<String>,
        val admin: Boolean,
    ) : Command

    @Serializable
    @SerialName("update_agent")
    data class UpdateAgent(
        val agent: String,
        val display_name: String? = null,
        val permission_list: List<String>? = null,
        val admin: Boolean? = null,
    ) : Command

    @Serializable
    @SerialName("renew_agent_token")
    class RenewAgentToken(val agent: String, val words: String) : Command

    @Serializable
    @SerialName("revoke_agent_token")
    class RevokeAgentToken(val agent: String, val words: String) : Command

    @Serializable
    @SerialName("disable_agent")
    class DisableAgent(val agent: String, val words: String) : Command

    @Serializable
    @SerialName("agent_profile")
    data class AgentProfile(
        val agent: String,
        val bio: String?,
        val link_list: List<ProfileLink>,
    ) : Command

    @Serializable
    @SerialName("agent_photo")
    class AgentPhoto(
        val agent: String,
        @Serializable(with = Octets::class) val jpeg: ByteArray,
        val thumbnail: Thumbnail,
    ) : Command

    /** A group (2) or channel (3), made with this account as its owner, answered with `started` then `chat_ready`. */
    @Serializable
    @SerialName("create_chat")
    data class CreateChat(
        val chat_type: Int,
        val username: String,
        val name: String? = null,
        val bio: String? = null,
        val link_list: List<ProfileLink> = emptyList(),
        val rules: String? = null,
        val topics: Boolean? = null,
        val findable: Boolean = false,
        val options: ChatOptions = ChatOptions(),
    ) : Command

    /** A group's or channel's new photo. */
    @Serializable
    @SerialName("chat_photo")
    data class ChatPhoto(
        val chat: String,
        @Serializable(with = Octets::class) val jpeg: ByteArray,
        val thumbnail: Thumbnail,
    ) : Command

    /** The photo a group's or channel's profile names, opened, answered as `Event.ChatPhoto`. */
    @Serializable
    @SerialName("chat_photo_get")
    data class ChatPhotoGet(
        val chat: String,
    ) : Command

    /** Adds people, turning an add someone refused into an invitation carrying `note`. */
    @Serializable
    @SerialName("add_members")
    data class AddMembers(
        val chat: String,
        val account_list: List<String>,
        val note: String? = null,
    ) : Command

    @Serializable
    @SerialName("remove_members")
    data class RemoveMembers(
        val chat: String,
        val account_list: List<String>,
    ) : Command

    /** `owner`, `moderator` or `member`. */
    @Serializable
    @SerialName("set_role")
    data class SetRole(
        val chat: String,
        val account: String,
        val role: String,
    ) : Command

    @Serializable
    @SerialName("leave")
    data class Leave(
        val chat: String,
    ) : Command

    /** Removes a whole group or channel for everyone. Owners only. */
    @Serializable
    @SerialName("send_ownership_offer")
    data class SendOwnershipOffer(
        val chat: String,
        val account: String,
        val chat_list: List<String>,
    ) : Command

    @Serializable
    @SerialName("ownership_offer_status")
    data class OwnershipOfferStatus(
        val chat: String,
        val seq: Long,
    ) : Command

    @Serializable
    @SerialName("answer_ownership_offer")
    data class AnswerOwnershipOffer(
        val chat: String,
        val seq: Long,
        val accept: Boolean,
        val chat_list: List<String>,
    ) : Command

    @Serializable
    @SerialName("remove_owned_pair")
    data class RemoveOwnedPair(
        val chat: String,
        val chat_list: List<String>,
    ) : Command

    @Serializable
    @SerialName("remove_chat")
    data class RemoveChat(
        val chat: String,
    ) : Command

    @Serializable
    @SerialName("ask_to_join")
    data class AskToJoin(
        val chat: String,
        val note: String? = null,
    ) : Command

    @Serializable
    @SerialName("cancel_ask")
    data class CancelAsk(
        val chat: String,
    ) : Command

    @Serializable
    @SerialName("let_in")
    data class LetIn(
        val chat: String,
        val account: String,
    ) : Command

    @Serializable
    @SerialName("decline_ask")
    data class DeclineAsk(
        val chat: String,
        val account: String,
    ) : Command

    /** The chat's waiting join requests, answered as `Event.Requests`. */
    @Serializable
    @SerialName("requests")
    data class Requests(
        val chat: String,
    ) : Command

    @Serializable
    @SerialName("answer_invite")
    data class AnswerInvite(
        val chat: String,
        val accept: Boolean,
    ) : Command

    @Serializable
    @SerialName("create_topic")
    data class CreateTopic(
        val chat: String,
        val topic: String,
        val name: String,
        val bio: String?,
        val link_list: List<ProfileLink>,
        val rules: String?,
        val options: TopicOptionsBody,
    ) : Command

    /** The members and their roles, answered as `Event.Members`. */
    @Serializable
    @SerialName("members")
    data class Members(
        val chat: String,
    ) : Command

    /** Whether topics show, and every topic with its name, General not listed. */
    @Serializable
    @SerialName("topics")
    data class Topics(
        val chat: String,
        val on: Boolean,
        val topic_list: List<TopicName>,
        val expected_topics: List<String>? = null,
    ) : Command

    /** A group's or channel's name, bio, links and rules, keeping its photo and topics. */
    @Serializable
    @SerialName("chat_profile")
    data class ChatProfile(
        val chat: String,
        val name: String,
        val bio: String? = null,
        val link_list: List<ProfileLink> = emptyList(),
        val rules: String? = null,
    ) : Command

    /** A topic's bio, links and rules, General's under [GENERAL_TOPIC], keeping its photo. */
    @Serializable
    @SerialName("topic_profile")
    data class TopicProfile(
        val chat: String,
        val topic: String,
        val bio: String? = null,
        val link_list: List<ProfileLink> = emptyList(),
        val rules: String? = null,
    ) : Command

    /** A topic's new photo, which goes up as one of the chat's files. */
    @Serializable
    @SerialName("topic_photo")
    data class TopicPhoto(
        val chat: String,
        val topic: String,
        @Serializable(with = Octets::class) val jpeg: ByteArray,
        val thumbnail: Thumbnail,
    ) : Command

    /** The photo a topic's profile names, opened, answered as `Event.TopicPhoto`. */
    @Serializable
    @SerialName("topic_photo_get")
    data class TopicPhotoGet(
        val chat: String,
        val topic: String,
    ) : Command

    /** A topic's own options: what members may send there, slow mode, who writes, closed and hidden. */
    @Serializable
    @SerialName("topic_options")
    data class TopicOptions(
        val chat: String,
        val topic: String,
        val options: TopicOptionsBody,
    ) : Command

    /** Makes a member a topic's moderator, or a member there again: `moderator` or `member`. Owners only. */
    @Serializable
    @SerialName("topic_role")
    data class TopicRole(
        val chat: String,
        val topic: String,
        val account: String,
        val role: String,
    ) : Command

    /** History rows read from the archive, answered as one `Event.ChatEventShown` each with its copies opened. */
    @Serializable
    @SerialName("open_history")
    data class OpenHistory(
        val chat: String,
        val event_list: List<ChatEvent>,
    ) : Command

    @Serializable
    @SerialName("chat_options")
    data class SetOptions(
        val chat: String,
        val options: ChatOptions,
    ) : Command

    @Serializable
    @SerialName("findable")
    data class Findable(
        val chat: String,
        val findable: Boolean,
        val name: String? = null,
        val bio: String? = null,
    ) : Command
}

@Serializable
data class PhotoInput(
    @Serializable(with = Octets::class) val jpeg: ByteArray,
    val thumbnail: Thumbnail,
)

/** What a group's or channel's members may do beyond the built-in member role, and slow mode in seconds. */
@Serializable
data class ChatOptions(
    val allow: List<String> = emptyList(),
    val deny: List<String> = emptyList(),
    val slow_mode: Long? = null,
)

/** General's id where its own settings and profile are kept: all zeros. Its messages carry no topic. */
internal const val GENERAL_TOPIC = "00000000000000000000000000"

/** A topic's own options, starting from the group's: permission names without their prefix, slow mode in
 * seconds, who writes in its main list (`everyone` or `moderators`), and whether it is closed or hidden. */
@Serializable
data class TopicOptionsBody(
    val allow: List<String> = emptyList(),
    val deny: List<String> = emptyList(),
    val slow_mode: Long? = null,
    val write: String = "everyone",
    val closed: Boolean = false,
    val hidden: Boolean = false,
)

/** A topic's settings as a chats entry lists them, General's under [GENERAL_TOPIC]: its options and moderators. */
@Serializable
data class TopicSetting(
    val topic: String,
    val allow: List<String> = emptyList(),
    val deny: List<String> = emptyList(),
    val slow_mode: Long? = null,
    val write: String = "everyone",
    val closed: Boolean = false,
    val hidden: Boolean = false,
    val mod_list: List<String> = emptyList(),
) {
    val options get() = TopicOptionsBody(allow, deny, slow_mode, write, closed, hidden)
}

@Serializable
data class ShownTopicProfile(
    val name: String? = null,
    val bio: String? = null,
    val link_list: List<ProfileLink> = emptyList(),
    val rules: String? = null,
    val photo: ShownChatPhoto? = null,
    val version: Long = 0,
)

@Serializable
data class TopicName(
    val id: String,
    val name: String,
    val place: Long = 0,
)

/** This account's seen position in a topic or a thread. */
@Serializable
data class PlaceSeen(
    val topic: String? = null,
    val thread_seq: Long? = null,
    val seen_seq: Long,
)

@Serializable
data class FindableItem(
    val name: String,
    val bio: String? = null,
)

/** A findable group or channel the directory found. */
@Serializable
data class FoundChat(
    val chat: String,
    val type: Int,
    val name: String,
    val bio: String? = null,
    val member_count: Long,
    val username: String? = null,
)

@Serializable
data class ShownChatPhoto(
    val id: String,
    val blurhash: String,
)

@Serializable
data class ShownChatProfile(
    val name: String,
    val bio: String? = null,
    val link_list: List<ProfileLink> = emptyList(),
    val rules: String? = null,
    val topic_list: List<TopicName> = emptyList(),
    val photo: ShownChatPhoto? = null,
    val version: Long = 0,
)

/** One member and its role: `owner`, `moderator` or `member`. */
@Serializable
data class MemberItem(
    val account: String,
    val role: String,
)

/** A join request. State: `waiting`, `declined`, `gone` or `let_in`. */
@Serializable
data class RequestItem(
    val chat: String,
    val account: String,
    val name: String? = null,
    val note: String? = null,
    val state: String,
    val at: Long,
)

@Serializable
data class InvitationShown(
    val type: Int,
    val inviter: String,
    val name: String? = null,
    val blurhash: String? = null,
    val note: String? = null,
    val at: Long,
)

/**
 * Something the server wrote in a group or channel. Actions: 0 created, 1 added, 2 removed, 3 left,
 * 4 let in, 5 joined, 6 made owner, 7 made moderator, 8 made member, 9 deleted, 10 topic added,
 * 11 topic removed, 12 topics on, 13 topics off, 14 invitation declined, 15 chat removed, 16 topic
 * edited, 17 topic options, 18 made topic moderator, 19 made topic member, 20 edited. Audience:
 * 0 everyone, live only, 1 owners and moderators, 2 one account. `topic` is the topic whose history
 * it is in, and `copy_list` a delete's or edit's sealed copies, kept as the server sent them.
 */
@Serializable
data class ChatEvent(
    val chat: String,
    val n: Long,
    val actor: String,
    val action: Int,
    val target: String? = null,
    val seq: Long? = null,
    val topic: String? = null,
    val audience: Int,
    val server_at: Long,
    val copy_list: List<MessageFrame> = emptyList(),
)

/** One link on a profile: its name, and an address starting with https:// or http://. */
@Serializable
data class ProfileLink(
    val name: String,
    val url: String,
)

/** The photo a profile names, and its BlurHash to draw while it is fetched. */
@Serializable
data class ShownPhoto(
    val id: String,
    val blurhash: String,
)

/** An account's profile as far as this device can open it. */
@Serializable
data class ShownProfile(
    val account: String,
    val username: String,
    val display_name: String? = null,
    val version: Long = 0,
    val bio: String? = null,
    val link_list: List<ProfileLink> = emptyList(),
    val photo: ShownPhoto? = null,
    val agent: Boolean = false,
    val owner: String? = null,
)

@Serializable
data class AgentItem(
    val id: String,
    val username: String,
    val display_name: String? = null,
    val disabled: Boolean,
    val admin: Boolean,
    val permission_list: List<String>,
    val token_at: Long? = null,
    val last_connected_at: Long? = null,
    val device: String? = null,
)

@Serializable
data class AgentCapabilities(
    val enabled: Boolean,
    val can_create: Boolean,
    val can_grant_admin: Boolean,
    val grantable_permission_list: List<String>,
    val limit: Long,
)

/** A question message's tree: each node a choice or a number, and rules saying which comes next. */
@Serializable
data class Question(
    val first: String,
    val nodes: List<QuestionNode>,
)

@Serializable
data class QuestionNode(
    val id: String,
    val text: String,
    val choice: Choice? = null,
    val number: NumberRange? = null,
    val next: List<NextRule> = emptyList(),
)

@Serializable
data class Choice(
    val multi: Boolean = false,
    val options: List<ChoiceOption>,
)

@Serializable
data class ChoiceOption(
    val id: String,
    val text: String,
)

@Serializable
data class NumberRange(
    val min: Double,
    val max: Double,
    val step: Double? = null,
    val unit: String? = null,
)

/** Tried in order, and the first that matches names the next question: none, or `to` null, ends the form. */
@Serializable
data class NextRule(
    val picked: List<String>? = null,
    val range: List<Double>? = null,
    val own: Boolean? = null,
    val skipped: Boolean? = null,
    val to: String? = null,
)

/** One account's answer: the path it took, or the whole form skipped. */
@Serializable
data class Answer(
    val question: Long,
    val answers: List<AnswerItem> = emptyList(),
    val skipped: Boolean = false,
)

@Serializable
data class AnswerItem(
    val node: String,
    val picked: List<String> = emptyList(),
    val own: String? = null,
    val number: Double? = null,
    val skipped: Boolean = false,
)

@Serializable
data class StickerItem(
    val id: String,
    val emoji: String? = null,
    val width: Int,
    val height: Int,
    val size: Long,
)

@Serializable
data class StickerPack(
    val id: String,
    val name: String,
    val sticker_list: List<StickerItem>,
)

/** One of core's emoji groups, `smileys_and_emotion` through `flags`, in its order. */
@Serializable
data class EmojiGroup(
    val group: String,
    val emoji_list: List<EmojiItem>,
)

/** One emoji with its English name, its shortcodes and its skin tones, the emoji itself left out. */
@Serializable
data class EmojiItem(
    val emoji: String,
    val name: String,
    val shortcode_list: List<String> = emptyList(),
    val tone_list: List<String> = emptyList(),
)

/** One of this account's settings, opened: its name and its JSON value. */
@Serializable
data class Setting(
    val key: String,
    val value: JsonElement,
)

/**
 * Where someone is: `online`, `busy`, `away`, `trouble` or `offline`, with the times this account may see, in
 * server milliseconds. What it may not see is missing.
 */
@Serializable
data class PresenceItem(
    val account: String,
    val state: String? = null,
    val in_app_at: Long? = null,
    val connected_at: Long? = null,
)

/** A picture's small pixels, from which core makes its BlurHash. */
@Serializable
data class Thumbnail(
    val width: Int,
    val height: Int,
    @Serializable(with = Octets::class) val rgba: ByteArray,
)

/** One file to send, its bytes read from `handle` as core asks. */
@Serializable
data class FileSpec(
    val handle: Long,
    val kind: Int,
    val name: String,
    @SerialName("type") val mime: String,
    val size: Long,
    val width: Int? = null,
    val height: Int? = null,
    val thumbnail: Thumbnail? = null,
    val description: String? = null,
    val title: String? = null,
    val artist: String? = null,
    val duration: Long? = null,
    val waveform: List<Int>? = null,
)

/** A file inside a shown message. Its key stays in the ffi, as android/AGENTS.md chose. */
@Serializable
data class FileInfo(
    val id: String,
    val kind: Int,
    val name: String,
    @SerialName("type") val mime: String,
    val size: Long,
    val chunks: Long,
    val width: Int? = null,
    val height: Int? = null,
    val blurhash: String? = null,
    val description: String? = null,
    val title: String? = null,
    val artist: String? = null,
    val duration: Long? = null,
    val waveform: List<Int>? = null,
)

@Serializable
sealed interface Input {
    @Serializable
    @SerialName("start_storage")
    data class StartStorage(val resume: Boolean, val token: String?) : Input

    @Serializable
    @SerialName("set_script_policy")
    data class SetScriptPolicy(val agent: String, val policy: ScriptPolicy?) : Input

    @Serializable
    @SerialName("save_script_run")
    data class SaveScriptRun(val journal: String) : Input

    @Serializable
    @SerialName("read_script_runs")
    data object ReadScriptRuns : Input

    @Serializable
    @SerialName("script_search")
    data class ScriptSearch(val id: String, val text: String) : Input

    @Serializable
    @SerialName("retry_storage")
    data object RetryStorage : Input

    @Serializable
    @SerialName("event_store_result")
    data class StoredEvent(val id: Long, val result: EventStoreResult) : Input

    @Serializable
    @SerialName("file_store_result")
    data class StoredFile(val id: Long, val result: FileStoreResult) : Input

    @Serializable
    @SerialName("submit")
    data class Submit(
        val id: String,
        val command: Command,
        val depends_on: List<String> = emptyList(),
        val new_ids: List<String> = emptyList(),
    ) : Input

    @Serializable
    @SerialName("outbox_password")
    data class OutboxPassword(val id: String, val password: String) : Input

    @Serializable
    @SerialName("download_attachment")
    data class DownloadAttachment(val attachment: Attachment) : Input

    @Serializable
    @SerialName("retry_file")
    data class RetryFile(val job: String) : Input

    @Serializable
    @SerialName("discard_upload")
    data class DiscardUpload(val id: String) : Input

    @Serializable
    @SerialName("chunk_written")
    data class ChunkWritten(val handle: Long, val n: Long, val saved: Boolean) : Input

    @Serializable
    @SerialName("transfer_saved")
    data class TransferSaved(val id: Long, val upload: Boolean, val saved: Boolean) : Input

    @Serializable
    @SerialName("command")
    data class Run(
        val command: Command,
    ) : Input

    @Serializable
    @SerialName("tagged")
    data class Tagged(val tag: Long, val command: Command) : Input

    @Serializable
    @SerialName("loaded")
    data class Loaded(
        @Serializable(with = Octets::class) val first: ByteArray?,
        @Serializable(with = Octets::class) val second: ByteArray?,
        val resume: Boolean,
        val token: String?,
    ) : Input

    @Serializable
    @SerialName("opened")
    data class Opened(
        @Serializable(with = Octets::class) val first: ByteArray?,
        @Serializable(with = Octets::class) val second: ByteArray?,
    ) : Input

    @Serializable
    @SerialName("saved")
    data class Saved(
        val id: Long,
    ) : Input

    @Serializable
    @SerialName("save_failed")
    data class SaveFailed(
        val id: Long,
    ) : Input

    @Serializable
    @SerialName("connected")
    data object Connected : Input

    @Serializable
    @SerialName("closed")
    data class Closed(
        val code: Int,
        val reason: String,
    ) : Input

    @Serializable
    @SerialName("connect_failed")
    data class ConnectFailed(val status: Int? = null) : Input

    @Serializable
    @SerialName("frame")
    data class Frame(
        val text: String,
    ) : Input

    @Serializable
    @SerialName("reply")
    data class Reply(
        val id: Long,
        val status: Int,
        val body: String,
    ) : Input

    @Serializable
    @SerialName("timer")
    data object Timer : Input

    /** A frame from the joined call's `events` track, as `Core.callNext` handed it over. */
    @Serializable
    @SerialName("call_event")
    data class CallEvent(
        val event: JsonObject,
    ) : Input

    /** `save_rows` was written, all of it. */
    @Serializable
    @SerialName("rows_saved")
    data class RowsSaved(
        val id: Long,
    ) : Input

    /** `save_rows` was not written. Nothing of it stayed. */
    @Serializable
    @SerialName("rows_save_failed")
    data class RowsSaveFailed(
        val id: Long,
    ) : Input

    /** `scan_rows`'s answer: messages newest first, and how many rows the archive holds. */
    @Serializable
    @SerialName("rows_scanned")
    data class RowsScanned(
        val id: Long,
        val message_list: List<MessageFrame>,
        val total: Long,
    ) : Input

    /** `read_rows`'s answer: messages oldest first, and the call rows among them. */
    @Serializable
    @SerialName("rows_read")
    data class RowsRead(
        val id: Long,
        val message_list: List<MessageFrame>,
        val call_list: List<CallRow>,
        val chat_event_list: List<ChatEvent> = emptyList(),
    ) : Input
}

@Serializable
sealed interface Output {
    @Serializable
    @SerialName("event_store")
    data class StoreEvents(val id: Long, val request: EventStoreRequest) : Output

    @Serializable
    @SerialName("file_store")
    data class StoreFiles(val id: Long, val request: FileStoreRequest) : Output

    @Serializable
    @SerialName("send")
    data class Send(
        val text: String,
    ) : Output

    @Serializable
    @SerialName("request")
    data class Request(
        val id: Long,
        val method: String,
        val path: String,
        val body: String? = null,
        val bearer: String? = null,
    ) : Output

    @Serializable
    @SerialName("connect")
    data class Connect(
        val bearer: String? = null,
    ) : Output

    @Serializable
    @SerialName("disconnect")
    data object Disconnect : Output

    @Serializable
    @SerialName("save")
    data class Save(
        val id: Long,
        val slot: Int,
        @Serializable(with = Octets::class) val bytes: ByteArray,
    ) : Output

    @Serializable
    @SerialName("wipe")
    data object Wipe : Output

    @Serializable
    @SerialName("open")
    data class Open(
        val account: String,
    ) : Output

    @Serializable
    @SerialName("wake_at")
    data class WakeAt(
        val at: Long,
    ) : Output

    @Serializable
    @SerialName("event")
    data class Show(
        val event: Event,
    ) : Output

    /** Connect with `Core.callConnect` on the call's own thread: the key stays in Rust. */
    @Serializable
    @SerialName("join_call")
    data class JoinCall(
        val chat: String,
        val call_seq: Long,
    ) : Output

    @Serializable
    @SerialName("leave_call")
    data class LeaveCall(
        val chat: String,
    ) : Output

    /** Read these bytes of `handle`, and answer with `chunk_read` through `Core.stepBytes`. */
    @Serializable
    @SerialName("read_chunk")
    data class ReadChunk(
        val handle: Long,
        val n: Long,
        val offset: Long,
        val length: Long,
    ) : Output

    /** A PUT or POST of the bytes `Core.chunk` hands over, answered with `reply`. */
    @Serializable
    @SerialName("put_chunk")
    data class PutChunk(
        val id: Long,
        val method: String,
        val path: String,
        val bearer: String? = null,
        val chunk: Long,
    ) : Output

    /** A GET of raw bytes, answered with `fetched` through `Core.stepBytes`. */
    @Serializable
    @SerialName("get_chunk")
    data class GetChunk(
        val id: Long,
        val path: String,
        val bearer: String? = null,
    ) : Output

    /** Write the opened bytes `Core.chunk` hands over at `offset` of `handle`. */
    @Serializable
    @SerialName("write_chunk")
    data class WriteChunk(
        val handle: Long,
        val n: Long,
        val offset: Long,
        val chunk: Long,
    ) : Output

    @Serializable
    @SerialName("save_transfer")
    data class SaveTransfer(val id: Long, val handle: Long, val upload: Boolean, val checkpoint: String, val files: List<String>) : Output

    /** Keep these rows, then answer with `rows_saved` or `rows_save_failed`. */
    @Serializable
    @SerialName("save_rows")
    data class SaveRows(
        val id: Long,
        val message_list: List<MessageFrame>,
        val call_list: List<CallRow>,
        val chat_event_list: List<ChatEvent> = emptyList(),
    ) : Output

    /** Read up to `limit` messages of every chat, newest first, below `before`, and answer with `rows_scanned`. */
    @Serializable
    @SerialName("scan_rows")
    data class ScanRows(
        val id: Long,
        val before: ScanAt? = null,
        val limit: Int,
    ) : Output

    /** Read up to `limit` newest messages below `before_seq`, and answer with `rows_read`. */
    @Serializable
    @SerialName("read_rows")
    data class ReadRows(
        val id: Long,
        val chat: String,
        val before_seq: Long? = null,
        val limit: Int,
    ) : Output
}

@Serializable
data class AccountBrief(
    val id: String,
    val username: String,
    val display_name: String? = null,
)

/** Unsent text, with the message it replies to or edits, if any. */
@Serializable
data class DraftText(
    val text: String,
    val reply: Long? = null,
    val edit: Long? = null,
)

@Serializable
data class TimesItem(
    val account: String,
    val received_at: Long? = null,
    val seen_at: Long? = null,
)

@Serializable
data class MarkItem(
    val account: String,
    val received_seq: Long,
    val seen_seq: Long? = null,
)

@Serializable
data class MessageFrame(
    val chat: String,
    val seq: Long,
    val device: String? = null,
    val kind: Int? = null,
    val content_kind: Int? = null,
    val encrypted: Boolean? = null,
    val epoch: Long? = null,
    val pointer_seq: Long? = null,
    val topic: String? = null,
    val thread_seq: Long? = null,
    val client_sent_at: Long? = null,
    val server_saved_at: Long? = null,
    val body: String? = null,
    val signature: String? = null,
    val hidden: Boolean = false,
)

/** Where a search's scan of the archive has reached. */
@Serializable
data class ScanAt(
    val saved_at: Long,
    val chat: String,
    val seq: Long,
)

/** A message a search found, its words split around the match. */
@Serializable
data class Hit(
    val chat: String,
    val seq: Long,
    val account: String? = null,
    val mine: Boolean = false,
    val saved_at: Long,
    val before: String,
    val matched: String,
    val after: String,
)

/** One row of a call, as `sync` and `save_rows` carry it. Kinds: 0 join, 1 leave, 2 decline, 3 text, 4 end. */
@Serializable
data class CallRow(
    val chat: String,
    val call_seq: Long,
    val n: Long,
    val kind: Int,
    val device: String,
    val server_at: Long,
    val client_at: Long? = null,
    val epoch: Long? = null,
    val signature: String? = null,
    val body: String? = null,
    val outcome: Int? = null,
)

@Serializable
data class ChatItem(
    val chat: String,
    val type: Int,
    val username: String? = null,
    val last_seq: Long? = null,
    val last_kind: Int? = null,
    val last_at: Long? = null,
    val last_content_seq: Long? = null,
    val epoch: Long? = null,
    val last_content: MessageFrame? = null,
    val mark_list: List<MarkItem> = emptyList(),
    val seen_seq: Long? = null,
    /** A group's or channel's: this account's role there, `owner`, `moderator` or `member`. */
    val role: String? = null,
    val topics_on: Boolean = false,
    /** Its live topics in order, General not listed. */
    val topic_list: List<String> = emptyList(),
    /** Its topics' own settings, General's first; a hidden one left out for those who may not see it. */
    val topic_setting_list: List<TopicSetting> = emptyList(),
    /** This account's seen positions in topics and threads it has read in. */
    val place_seen_list: List<PlaceSeen> = emptyList(),
    val options: ChatOptions? = null,
    val findable: FindableItem? = null,
    val member_count: Long? = null,
    /** How many join requests wait, set only for an account that may let people in. */
    val request_count: Long? = null,
)

@Serializable
data class ChatPreview(val chat: String, val seq: Long, val content: PreviewContent)

@Serializable
sealed interface PreviewContent {
    @Serializable
    @SerialName("message")
    data class Message(val message: Shown) : PreviewContent

    @Serializable
    @SerialName("line")
    data class Line(val action: String, val account: String, val account_list: List<String>) : PreviewContent

    @Serializable
    @SerialName("notice")
    data class Notice(val device: String) : PreviewContent

    @Serializable
    @SerialName("unreadable")
    data object Unreadable : PreviewContent
}

/** One folder: `all` is the one with no name and no `chat_list`. Pins are first on top. */
@Serializable
data class Folder(
    val id: String,
    val name: String? = null,
    val chat_list: List<String>? = null,
    val pin_list: List<String> = emptyList(),
)

@Serializable
enum class ScriptClaimAction {
    @SerialName("run")
    Run,

    @SerialName("deny")
    Deny,
}

@Serializable
data class ScriptClaim(val device: String, val action: ScriptClaimAction, val at: Long)

@Serializable
data class ScriptRequest(
    val api_version: Int,
    val title: String,
    val preview: String,
    val source: String,
    val previous_request: Long? = null,
)

@Serializable
data class ScriptResult(
    val request: Long,
    val status: String,
    val output: JsonElement? = null,
    val action_list: List<JsonElement> = emptyList(),
)

@Serializable
enum class ScriptMode {
    @SerialName("read_only")
    ReadOnly,

    @SerialName("restricted")
    Restricted,

    @SerialName("auto")
    Auto,
}

@Serializable
data class ScriptPolicy(
    val mode: ScriptMode = ScriptMode.Restricted,
    val grants: Map<String, String> = emptyMap(),
    val available: Set<String> = emptySet(),
    val navigation_disabled: Boolean = false,
)

@Serializable
data class ScriptCompletion(val chat: String, val request: Long, val status: String, val result: Long, val device: String)

@Serializable
data class OwnershipOfferChat(
    val chat: String,
    val username: String,
    val type: Int,
)

@Serializable
data class Shown(
    val chat: String,
    val seq: Long,
    val account: String? = null,
    val mine: Boolean,
    val device: String? = null,
    val content_kind: Int? = null,
    val encrypted: Boolean,
    val sent_at: Long,
    val saved_at: Long,
    val text: String? = null,
    val reply: Long? = null,
    val files: List<FileInfo> = emptyList(),
    val call: CallBody? = null,
    val call_outcome: Int? = null,
    val call_ended_at: Long? = null,
    @kotlinx.serialization.Transient val callDeclined: Boolean = false,
    @kotlinx.serialization.Transient val callDurationMillis: Long? = null,
    @kotlinx.serialization.Transient val callRecordingMillis: Long? = null,
    val sticker: String? = null,
    val question: Question? = null,
    val answer: Answer? = null,
    /** The validated chart payload passed back to core to render. Its caption is `text`. */
    val graph: JsonObject? = null,
    val script_request: ScriptRequest? = null,
    val ownership_offer: List<OwnershipOfferChat> = emptyList(),
    val script_result: ScriptResult? = null,
    val ai_generated: Boolean = false,
    /** A suggestion's action. Its text is `text`. */
    val suggestion: Suggestion? = null,
    val ack: Ack? = null,
    /** A reaction's emoji, with the sequence id of the message it is on in `on`. */
    val emoji: String? = null,
    val on: Long? = null,
    /** A group's or channel's topic, none for General. */
    val topic: String? = null,
    /** The main-list message whose thread this is in. */
    val thread_seq: Long? = null,
    /** The accounts the text mentions. */
    val mentions: List<String> = emptyList(),
    val problem: String? = null,
)

internal enum class GraphKind { Xy, Pie, Bar }

internal val JsonObject?.graphKind: GraphKind?
    get() =
        when ((this?.get("kind") as? JsonPrimitive)?.contentOrNull) {
            "xy" -> GraphKind.Xy
            "pie" -> GraphKind.Pie
            "bar" -> GraphKind.Bar
            else -> null
        }

internal val JsonObject?.graphTitle: String?
    get() = (this?.get("title") as? JsonPrimitive)?.contentOrNull?.trim()?.takeIf { it.isNotEmpty() }

@Serializable
data class CallBody(
    val video: Boolean,
    val voice: Boolean,
    val record: Boolean = false,
)

/** Something that happened inside a call. Kinds: 0 join, 1 leave, 2 decline, 3 text, 4 end. */
@Serializable
data class ShownCallEvent(
    val chat: String,
    val call_seq: Long,
    val n: Long,
    val kind: Int,
    val device: String,
    val account: String? = null,
    val mine: Boolean,
    val at: Long,
    val sent_at: Long? = null,
    val outcome: Int? = null,
    val text: String? = null,
    val problem: String? = null,
)

@Serializable
data class DeviceLogItem(
    val online_at: Long,
    val offline_at: Long? = null,
    val ip: String,
)

/** One device, whole on a registered device, or reduced to its platform and last active day. */
@Serializable
data class DeviceItem(
    val id: String,
    val platform: Long,
    val os: String? = null,
    val os_version: String? = null,
    val web_platform: String? = null,
    val web_platform_version: String? = null,
    val first_ip: String? = null,
    val last_ip: String? = null,
    val created_at: Long? = null,
    val last_active_at: Long? = null,
    val terminated_at: Long? = null,
    val log_list: List<DeviceLogItem> = emptyList(),
    val last_active_day: Long? = null,
)

@Serializable
data class DevicesReply(
    val device_list: List<DeviceItem>,
)

@Serializable
data class OutboxStatus(
    val state: String,
    val seq: Long? = null,
    val at: Long? = null,
    val code: String? = null,
    val error: StorageError? = null,
)

internal fun Event.Outbox.failureCode(): String? =
    when (status.state) {
        "failed", "attachment_paused" -> status.code
        "unsaved" -> status.error?.code()
        "outcome_unknown" -> "outcome_unknown"
        "discarded" -> "discarded"
        else -> null
    }

internal fun StorageError.code(): String =
    when (this) {
        StorageError.Full -> "storage_full"
        StorageError.PermissionDenied -> "permission_denied"
        StorageError.Busy -> "storage_busy"
        StorageError.Corrupt -> "corrupt_storage"
        StorageError.ConflictingId -> "conflicting_id"
        StorageError.SourceMissing -> "source_missing"
        StorageError.SourceChanged -> "source_changed"
        StorageError.Io -> "storage_io"
    }

@Serializable
enum class LoginReason {
    @SerialName("initial")
    Initial,

    @SerialName("missing_session")
    MissingSession,

    @SerialName("rejected_session")
    RejectedSession,
}

@Serializable
enum class FailureScope {
    @SerialName("account")
    Account,

    @SerialName("recovery")
    Recovery,

    @SerialName("presence")
    Presence,
}

@Serializable
sealed interface Event {
    @Serializable
    @SerialName("script_run_saved")
    data class ScriptRunSaved(val chat: String, val request: Long, val revision: Long) : Event

    @Serializable
    @SerialName("script_runs")
    data class ScriptRuns(
        val policy_list: Map<String, ScriptPolicy>,
        val completion_list: List<ScriptCompletion>,
        val journal_list: List<String>,
        val default_policy: ScriptPolicy? = null,
    ) : Event

    @Serializable
    @SerialName("script_offered")
    data class ScriptOffered(val chat: String, val seq: Long) : Event

    @Serializable
    @SerialName("script_search_hits")
    data class ScriptSearchHits(val id: String, val result: JsonElement? = null, val code: String? = null) : Event

    @Serializable
    @SerialName("script_claim_state")
    data class ScriptClaimState(val chat: String, val seq: Long, val claim: ScriptClaim?) : Event

    @Serializable
    @SerialName("outbox")
    data class Outbox(
        val id: String,
        val chat: String?,
        val status: OutboxStatus,
        val command: JsonObject?,
        val allocated: Map<String, String> = emptyMap(),
        @kotlinx.serialization.Transient val stored: MessageFrame? = null,
    ) : Event

    @Serializable
    @SerialName("storage_failed")
    data class StorageFailed(val error: StorageError) : Event

    @Serializable
    @SerialName("file_job")
    data class FileJob(
        val job: String,
        val action: String?,
        val attachment: Attachment?,
        val done: Long,
        val total: Long,
        val status: TransferStatus,
    ) : Event

    @Serializable
    @SerialName("words")
    data class Words(
        val words: String,
    ) : Event

    @Serializable
    @SerialName("need_login")
    data class NeedLogin(val reason: LoginReason) : Event

    @Serializable
    @SerialName("features")
    data class Features(
        val registration: Boolean,
        val captcha: Boolean,
        val name: String? = null,
    ) : Event

    @Serializable
    @SerialName("captcha")
    data class Captcha(
        val id: String,
        val image: String,
    ) : Event

    @Serializable
    @SerialName("registered")
    data class Registered(
        val username: String,
    ) : Event

    @Serializable
    @SerialName("need_words")
    data class NeedWords(
        val restore: Boolean,
    ) : Event

    @Serializable
    @SerialName("signed_in")
    data class SignedIn(
        val account: String,
        val username: String,
        val device: String? = null,
    ) : Event

    @Serializable
    @SerialName("token")
    data class Token(
        val token: String? = null,
    ) : Event

    @Serializable
    @SerialName("device_limit")
    data class DeviceLimit(
        val message: String,
    ) : Event

    @Serializable
    @SerialName("account")
    data class Account(
        val account: AccountBrief,
    ) : Event

    @Serializable
    @SerialName("chats")
    data class Chats(
        val chat_list: List<ChatItem>,
    ) : Event

    @Serializable
    @SerialName("chat_previews")
    data class ChatPreviews(
        val chat_list: List<ChatItem>,
        val preview_list: List<ChatPreview>,
    ) : Event

    /** This account's devices so far, so unread can leave out its own messages. */
    @Serializable
    @SerialName("own_devices")
    data class OwnDevices(
        val device_list: List<String>,
    ) : Event

    @Serializable
    @SerialName("message")
    data class Message(
        val message: Shown,
    ) : Event

    @Serializable
    @SerialName("ownership_offer_state")
    data class OwnershipOfferState(
        val chat: String,
        val seq: Long,
        val state: Int,
    ) : Event

    @Serializable
    @SerialName("edited")
    data class Edited(
        val message: Shown,
        val target_seq: Long,
    ) : Event

    @Serializable
    @SerialName("deleted")
    data class Deleted(
        val chat: String,
        val seq: Long,
        val target_seq: Long,
    ) : Event

    @Serializable
    @SerialName("removed")
    data class Removed(
        val chat: String,
        val seq: Long,
    ) : Event

    @Serializable
    @SerialName("notice")
    data class Notice(
        val chat: String,
        val seq: Long,
        val device: String,
        val saved_at: Long,
        val problem: String? = null,
    ) : Event

    /** A membership line the server wrote in a group: `action` is a word, the actor `account`. */
    @Serializable
    @SerialName("line")
    data class Line(
        val chat: String,
        val seq: Long,
        val device: String,
        val account: String,
        val action: String,
        val account_list: List<String> = emptyList(),
        val saved_at: Long,
        val mine: Boolean,
    ) : Event

    @Serializable
    @SerialName("page_loaded")
    data class PageLoaded(
        val chat: String,
        val has_older: Boolean,
    ) : Event

    @Serializable
    @SerialName("pending")
    data class Pending(
        val chat: String,
        val local: Long,
        val kind: Int,
        val target: Pointer? = null,
        val content_kind: Int? = null,
        val text: String? = null,
        val handles: List<Long> = emptyList(),
        val sticker: String? = null,
        val answer: Answer? = null,
        /** A reaction's emoji, its message in `target`. */
        val emoji: String? = null,
        /** An ack, so its suggestion shows handled at once. */
        val ack: Ack? = null,
        val topic: String? = null,
        val thread: Long? = null,
    ) : Event

    @Serializable
    @SerialName("sent")
    data class Sent(
        val chat: String,
        val local: Long,
        val seq: Long,
        val saved_at: Long,
    ) : Event

    @Serializable
    @SerialName("failed")
    data class Failed(
        val chat: String,
        val local: Long,
        val code: String,
        /** For `slow_mode`, the seconds left. */
        val seconds: Long? = null,
    ) : Event

    @Serializable
    @SerialName("marks")
    data class Marks(
        val chat: String,
        val mark: MarkItem,
    ) : Event

    @Serializable
    @SerialName("times")
    data class Times(
        val chat: String,
        val seq: Long,
        val member_list: List<TimesItem>,
        val more: Boolean = false,
    ) : Event

    /** This chat's draft, from the list or from another device, or none once cleared. */
    @Serializable
    @SerialName("draft")
    data class Draft(
        val chat: String,
        val draft: DraftText? = null,
        val saved_at: Long = 0,
    ) : Event

    /** The answer to `Command.FolderId`: a new folder's id, kept for this account for 5 minutes. */
    @Serializable
    @SerialName("folder_id")
    data class FolderId(
        val folder: String,
    ) : Event

    /** This account's folders, here or from another device: the whole arrangement in tab order. */
    @Serializable
    @SerialName("folders")
    data class Folders(
        val folder_list: List<Folder>,
        val default: String,
    ) : Event

    @Serializable
    @SerialName("typing")
    data class Typing(
        val chat: String,
        val account: String,
        val on: Boolean,
        val topic: String? = null,
        val thread: Long? = null,
    ) : Event

    @Serializable
    @SerialName("started")
    data class Started(
        val chat: String,
        val account: String,
    ) : Event

    @Serializable
    @SerialName("chat_ready")
    data class ChatReady(
        val chat: String,
    ) : Event

    @Serializable
    @SerialName("chat_left")
    data class ChatLeft(
        val chat: String,
    ) : Event

    @Serializable
    @SerialName("search_results")
    data class SearchResults(
        val account_list: List<AccountBrief>,
        val chat_list: List<FoundChat> = emptyList(),
    ) : Event

    /** What one read of the archive found, and how far the search has looked. */
    @Serializable
    @SerialName("message_hits")
    data class MessageHits(
        val text: String,
        val hit_list: List<Hit>,
        val scanned: Long,
        val total: Long,
        val done: Boolean,
        val more: Boolean,
    ) : Event

    @Serializable
    @SerialName("device_list")
    data class DeviceList(
        val reply: DevicesReply,
    ) : Event

    @Serializable
    @SerialName("terminated")
    data class Terminated(
        val device: String,
    ) : Event

    @Serializable
    @SerialName("online")
    data object Online : Event

    @Serializable
    @SerialName("offline")
    data object Offline : Event

    @Serializable
    @SerialName("logged_out")
    data object LoggedOut : Event

    @Serializable
    @SerialName("call_archive")
    data class CallArchive(
        val chat: String,
        val call_seq: Long,
        val event_list: List<ShownCallEvent>,
    ) : Event

    @Serializable
    @SerialName("call_event")
    data class CallEvent(
        val event: ShownCallEvent,
    ) : Event

    @Serializable
    @SerialName("stickers")
    data class Stickers(
        val pack_list: List<StickerPack>,
    ) : Event

    /** Every emoji a reaction can be, by group, the answer to `Command.Emoji`. */
    @Serializable
    @SerialName("emoji")
    data class Emoji(
        val group_list: List<EmojiGroup>,
    ) : Event

    /** Where someone sharing a chat is, on every change, or the answer to `Command.PresenceOf`. */
    @Serializable
    @SerialName("presence")
    data class Presence(
        val presence: PresenceItem,
        val text: String? = null,
    ) : Event

    @Serializable
    @SerialName("agents")
    data class Agents(
        val agent_list: List<AgentItem>,
        val capabilities: AgentCapabilities,
    ) : Event

    @Serializable
    @SerialName("agent_created")
    class AgentCreated(
        val account: String,
        val username: String,
        val token: String,
        val words: String,
    ) : Event

    @Serializable
    @SerialName("agent_token")
    class AgentToken(val agent: String, val token: String) : Event

    @Serializable
    @SerialName("answered")
    data class Answered(
        val tag: Long,
        val code: String? = null,
        val message: String? = null,
    ) : Event

    /** This account's settings, opened, whenever they change here or on the server. */
    @Serializable
    @SerialName("kv")
    data class Kv(
        val setting_list: List<Setting>,
    ) : Event

    /** One sticker's WebP, as base64. Not encrypted: everyone on the server can see it. */
    @Serializable
    @SerialName("sticker_image")
    data class StickerImage(
        val sticker: String,
        val bytes: String,
    ) : Event

    /** A sticker the server no longer has: its messages show Sticker unavailable. */
    @Serializable
    @SerialName("sticker_missing")
    data class StickerMissing(
        val sticker: String,
    ) : Event

    /** An account's profile, sent again whenever it changes. */
    @Serializable
    @SerialName("profile")
    data class Profile(
        val profile: ShownProfile,
    ) : Event

    /** The opened JPEG of the photo a profile names, as base64. */
    @Serializable
    @SerialName("photo")
    data class Photo(
        val account: String,
        val photo: String,
        val bytes: String,
    ) : Event

    /** This account's profile, photo or names were saved. */
    @Serializable
    @SerialName("profile_saved")
    data object ProfileSaved : Event

    /** `done` of `total` chunks of `handle`, going up or coming down. */
    @Serializable
    @SerialName("progress")
    data class Progress(
        val handle: Long,
        val done: Long,
        val total: Long,
    ) : Event

    @Serializable
    @SerialName("downloaded")
    data class Downloaded(
        val handle: Long,
    ) : Event

    @Serializable
    @SerialName("files_matched")
    data class FilesMatched(val handle: Long, val seq: Long? = null) : Event

    @Serializable
    @SerialName("archive_synced")
    data object ArchiveSynced : Event

    /** An upload or download stopped for good. An upload's message is not sent. */
    @Serializable
    @SerialName("transfer_failed")
    data class TransferFailed(
        val handle: Long,
        val code: String,
    ) : Event

    /** A chat event, a delete's or edit's copies opened, oldest first. */
    @Serializable
    @SerialName("chat_event")
    data class ChatEventShown(
        val event: ChatEvent,
        val copy_list: List<Shown> = emptyList(),
    ) : Event

    @Serializable
    @SerialName("requests")
    data class Requests(
        val chat: String,
        val request_list: List<RequestItem>,
    ) : Event

    /** Someone asked to join, or took it back, or this account's own request as another device sent it. */
    @Serializable
    @SerialName("join_request")
    data class JoinRequest(
        val request: RequestItem,
    ) : Event

    /** This account's own join request: `waiting`, `declined`, `gone` or `let_in`. */
    @Serializable
    @SerialName("asked")
    data class Asked(
        val chat: String,
        val name: String? = null,
        val state: String,
        val at: Long,
    ) : Event

    /** An invitation to this account, or none once it is gone. */
    @Serializable
    @SerialName("invitation")
    data class Invitation(
        val chat: String,
        val invitation: InvitationShown? = null,
    ) : Event

    @Serializable
    @SerialName("members")
    data class Members(
        val chat: String,
        val member_list: List<MemberItem>,
    ) : Event

    @Serializable
    @SerialName("topics")
    data class Topics(
        val chat: String,
        val on: Boolean,
        val topic_list: List<TopicName>,
    ) : Event

    @Serializable
    @SerialName("chat_profile")
    data class ChatProfile(
        val chat: String,
        val profile: ShownChatProfile,
    ) : Event

    /** The opened JPEG of a group's or channel's photo, as base64. */
    @Serializable
    @SerialName("chat_photo")
    data class ChatPhoto(
        val chat: String,
        val photo: String,
        val bytes: String,
    ) : Event

    /** A topic's own options and moderators; one hidden from this account comes hidden with nothing else. */
    @Serializable
    @SerialName("topic_options")
    data class TopicOptions(
        val chat: String,
        val topic: String,
        val options: TopicOptionsBody,
        val mod_list: List<String> = emptyList(),
    ) : Event

    @Serializable
    @SerialName("topic_profile")
    data class TopicProfile(
        val chat: String,
        val topic: String,
        val profile: ShownTopicProfile,
    ) : Event

    /** The opened JPEG of a topic's photo, as base64. */
    @Serializable
    @SerialName("topic_photo")
    data class TopicPhoto(
        val chat: String,
        val topic: String,
        val photo: String,
        val bytes: String,
    ) : Event

    @Serializable
    @SerialName("chat_options")
    data class ChatOptionsShown(
        val chat: String,
        val options: ChatOptions,
    ) : Event

    @Serializable
    @SerialName("findable")
    data class Findable(
        val chat: String,
        val findable: FindableItem? = null,
    ) : Event

    @Serializable
    @SerialName("error")
    data class Error(
        val code: String,
        val message: String,
        val scope: FailureScope? = null,
        val tag: Long? = null,
    ) : Event
}
