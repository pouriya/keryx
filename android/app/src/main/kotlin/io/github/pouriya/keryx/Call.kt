// A call: its screens and everything they drive. The
// camera draws straight into the H.264 encoder, the microphone feeds the Opus encoder, and both go
// to keryx-moq through the ffi, which seals them. What arrives is decoded here: Opus through a
// small jitter buffer to the speaker, and H.264 straight into a SurfaceView. The key never leaves
// Rust. Nothing here logs, since what passes through is the call itself. See android/AGENTS.md.

package io.github.pouriya.keryx

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.params.OutputConfiguration
import android.hardware.camera2.params.SessionConfiguration
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.NoiseSuppressor
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Range
import android.util.Size
import android.view.Surface
import android.view.SurfaceHolder
import android.view.SurfaceView
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Slider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextDirection
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.Executor
import java.util.concurrent.Semaphore
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.abs

private const val RATE = 48_000
private const val FRAME_SAMPLES = 960
private const val FRAME_BYTES = FRAME_SAMPLES * 2
private const val VIDEO_BITRATE = 500_000
private const val VIDEO_FPS = 15

/** The jitter buffer's start and limit, in 20 ms frames: 60 ms growing to 200 ms. */
private const val JITTER_START = 3
private const val JITTER_MOST = 10

internal data class CallDevices(
    val microphone: Boolean = false,
    val camera: Boolean = false,
    val record: Boolean = false,
)

internal class CallPreview(
    val chat: String,
    val incoming: Shown? = null,
) {
    var microphone by mutableStateOf(false)
    var camera by mutableStateOf(false)
    var record by mutableStateOf(false)
    val recordingRequested get() = incoming?.call?.record == true
}

/** One joined call. `start()` connects on the call's own thread; `close()` stops everything. */
internal class CallSession(
    private val context: Context,
    private val engine: Engine,
    val chat: String,
    val callSeq: Long,
    devices: CallDevices,
    waiting: Boolean,
    private val degrees: Int,
    private val closed: (String) -> Unit,
) {
    var recordingStatus by mutableStateOf<Int?>(null)
        private set
    var ready by mutableStateOf(false)
        private set
    var waitingForPeer by mutableStateOf(waiting)
        private set
    var startedAt by mutableStateOf<Long?>(null)
        private set
    val microphoneOn = mutableStateOf(devices.microphone && has(Manifest.permission.RECORD_AUDIO))
    val videoOn = mutableStateOf(devices.camera && has(Manifest.permission.CAMERA))
    val remoteVideo = mutableStateOf(false)
    val remoteAspect = mutableStateOf(9f / 16f)
    val texts = mutableStateListOf<ShownCallEvent>()
    var audioOutput by mutableStateOf(CallAudioRoute.Speaker)
        private set
    var audioChoices by mutableStateOf<List<CallAudioRoute>>(emptyList())
        private set
    private val cameras = context.getSystemService(Context.CAMERA_SERVICE) as CameraManager
    private val frontLens by lazy { cameraFacing(cameras, CameraCharacteristics.LENS_FACING_FRONT) }
    private val backLens by lazy { cameraFacing(cameras, CameraCharacteristics.LENS_FACING_BACK) }
    val canFlip: Boolean get() = frontLens != null && backLens != null

    private val handle = engine.handle

    @Volatile private var running = true

    @Volatile private var connected = false

    @Volatile private var sendVoice = microphoneOn.value

    private val microphoneChanged = Semaphore(0)

    @Volatile private var sendVideo = videoOn.value

    private val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private val audioDevices =
        object : AudioDeviceCallback() {
            override fun onAudioDevicesAdded(addedDevices: Array<AudioDeviceInfo>) = audioChanged()

            override fun onAudioDevicesRemoved(removedDevices: Array<AudioDeviceInfo>) = audioChanged()
        }
    private var unwatchRoute: (() -> Unit)? = null
    private var audioWatching = false
    private val cameraThread = HandlerThread("keryx-camera").apply { start() }
    private val cameraHandler = Handler(cameraThread.looper)

    // Set once the camera's thread has quit: Camera2's onClosed and a destroyed preview still post
    // after that, and a post to a dead thread logs a warning, so they are dropped here.
    @Volatile private var cameraGone = false

    private fun onCamera(block: () -> Unit) {
        if (!cameraGone) cameraHandler.post(block)
    }

    private val cameraExecutor = Executor { onCamera(it::run) }

    // Only the camera's thread touches these.
    private var camera: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var preview: Surface? = null
    private var useRear = false
    private var size = Size(640, 360)
    private var rotation = 0

    @Volatile private var encoder: MediaCodec? = null

    // Only the receive thread touches these, apart from the surface the screen hands over.
    private val players = HashMap<String, CallAudioPlayer>()
    private val decoder = CallVideoDecoder()

    @Volatile private var remoteSurface: Surface? = null

    @Volatile private var remoteRotation = 0

    @Volatile private var remoteSize = Size(640, 360)

    val previewHolder =
        object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                val surface = holder.surface
                onCamera {
                    preview = surface
                    openCamera()
                }
            }

            override fun surfaceChanged(
                holder: SurfaceHolder,
                format: Int,
                width: Int,
                height: Int,
            ) = Unit

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                onCamera {
                    closeCamera()
                    preview = null
                }
            }
        }

    val remoteHolder =
        object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                remoteSurface = holder.surface
            }

            override fun surfaceChanged(
                holder: SurfaceHolder,
                format: Int,
                width: Int,
                height: Int,
            ) = Unit

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                remoteSurface = null
            }
        }

    private fun has(permission: String) = context.checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED

    fun start() {
        audio.mode = AudioManager.MODE_IN_COMMUNICATION
        audioChoices = routes()
        val firstRoute = audioChoices.firstOrNull { it.headset } ?: CallAudioRoute.Speaker
        if (!output(firstRoute) && firstRoute != CallAudioRoute.Speaker) output(CallAudioRoute.Speaker)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val changedRoute =
                AudioManager.OnCommunicationDeviceChangedListener { device ->
                    if (running && device != null) audioRouteOf(device)?.let { audioOutput = it }
                }
            audio.addOnCommunicationDeviceChangedListener(context.mainExecutor, changedRoute)
            unwatchRoute = { audio.removeOnCommunicationDeviceChangedListener(changedRoute) }
        }
        audio.registerAudioDeviceCallback(audioDevices, Handler(context.mainLooper))
        audioWatching = true
        Thread({
            val opened = Core.callConnect(handle, engine.base ?: "")
            if (!running) return@Thread
            connected = opened
            if (!connected) {
                closed("connect_failed")
                engine.send(Command.LeaveCall(chat))
                return@Thread
            }
            ready = true
            if (!waitingForPeer) startedAt = SystemClock.elapsedRealtime()
            sendState()
            Thread(::receive, "keryx-call-receive").start()
            onCamera(::openCamera)
            while (running) {
                if (sendVoice && runCatching(::capture).isFailure) microphone(false)
                microphoneChanged.acquireUninterruptibly()
            }
        }, "keryx-call").start()
    }

    fun close() {
        running = false
        connected = false
        microphoneChanged.release()
        onCamera {
            closeCamera()
            cameraGone = true
            cameraThread.quitSafely()
        }
        if (audioWatching) {
            audioWatching = false
            audio.unregisterAudioDeviceCallback(audioDevices)
            unwatchRoute?.invoke()
            unwatchRoute = null
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) audio.clearCommunicationDevice() else olderOutput(null)
        audio.mode = AudioManager.MODE_NORMAL
    }

    fun microphone(on: Boolean) {
        if (sendVoice == on) return
        microphoneOn.value = on
        sendVoice = on
        microphoneChanged.release()
        sendState()
    }

    fun event(event: ShownCallEvent) {
        if (event.kind == 6 || event.kind == 7 || event.kind == 9) recordingStatus = event.kind
        if (event.kind == 6) {
            sendState()
            keyframe()
        }
        if (event.kind == 0) {
            if (waitingForPeer && !event.mine) {
                waitingForPeer = false
                if (ready) startedAt = SystemClock.elapsedRealtime()
            }
            keyframe()
        }
        if (event.kind == 3 && texts.none { it.n == event.n }) texts.add(event)
    }

    fun video(on: Boolean) {
        videoOn.value = on
        sendVideo = on
        onCamera { if (on) openCamera() else closeCamera() }
        sendState()
    }

    fun flip() =
        onCamera {
            if (sendVideo && canFlip) {
                useRear = !useRear
                closeCamera()
                openCamera()
            }
        }

    /** Someone joined: they get a keyframe now, not at the next one. */
    fun keyframe() {
        try {
            encoder?.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0) })
        } catch (_: IllegalStateException) {
            // The encoder is stopping, and the next one starts with a keyframe anyway.
        }
    }

    private fun sendState() {
        if (!connected) {
            return
        }
        val state =
            buildJsonObject {
                put("video", sendVideo)
                put("voice", sendVoice && has(Manifest.permission.RECORD_AUDIO))
                if (sendVideo) {
                    put("width", size.width)
                    put("height", size.height)
                    put("rotation", rotation)
                }
            }
        Core.callState(handle, state.toString())
    }

    private fun devices(): List<AudioDeviceInfo> =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            audio.availableCommunicationDevices
        } else {
            audio.getDevices(AudioManager.GET_DEVICES_OUTPUTS).toList()
        }

    private fun routes(): List<CallAudioRoute> {
        val available = devices().mapNotNull(::audioRouteOf).toSet()
        return CallAudioRoute.entries.filter { route ->
            route in available &&
                (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S || route != CallAudioRoute.Earpiece || CallAudioRoute.Wired !in available)
        }
    }

    private fun audioChanged() {
        if (!running) return
        audioChoices = routes()
        if (audioOutput !in audioChoices) {
            output(audioChoices.firstOrNull { it.headset } ?: CallAudioRoute.Speaker)
        }
    }

    fun output(route: CallAudioRoute): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val device = devices().firstOrNull { audioRouteOf(it) == route } ?: return false
            if (!audio.setCommunicationDevice(device)) return false
        } else {
            olderOutput(route)
        }
        audioOutput = route
        return true
    }

    /** Android 10 and 11 have no list of communication devices to set. */
    @Suppress("DEPRECATION")
    private fun olderOutput(route: CallAudioRoute?) {
        runCatching {
            val bluetooth = route == CallAudioRoute.Bluetooth
            if (bluetooth && !audio.isBluetoothScoOn) audio.startBluetoothSco()
            if (!bluetooth && audio.isBluetoothScoOn) audio.stopBluetoothSco()
            audio.isBluetoothScoOn = bluetooth
            audio.isSpeakerphoneOn = route == CallAudioRoute.Speaker
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Sending
    // ---------------------------------------------------------------------------------------------

    /** The microphone into Opus, 20 ms at a time, on the call's own thread until the call ends. */
    private fun capture() {
        if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            return
        }
        val least = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val record =
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_COMMUNICATION,
                RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                maxOf(least, FRAME_BYTES * 4),
            )
        if (record.state != AudioRecord.STATE_INITIALIZED) {
            record.release()
            return
        }
        val echo = if (AcousticEchoCanceler.isAvailable()) AcousticEchoCanceler.create(record.audioSessionId) else null
        echo?.enabled = true
        val noise = if (NoiseSuppressor.isAvailable()) NoiseSuppressor.create(record.audioSessionId) else null
        noise?.enabled = true
        val format =
            MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_OPUS, RATE, 1).apply {
                setInteger(MediaFormat.KEY_BIT_RATE, 24_000)
            }
        val opus = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS)
        opus.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
        opus.start()
        record.startRecording()
        val pcm = ByteArray(FRAME_BYTES)
        val info = MediaCodec.BufferInfo()
        try {
            while (running && sendVoice) {
                val read = record.read(pcm, 0, pcm.size)
                if (read <= 0 || !sendVoice) break
                val input = opus.dequeueInputBuffer(10_000)
                if (input >= 0) {
                    opus.getInputBuffer(input)?.apply {
                        clear()
                        put(pcm, 0, read)
                    }
                    opus.queueInputBuffer(input, 0, read, System.nanoTime() / 1000, 0)
                }
                while (true) {
                    val output = opus.dequeueOutputBuffer(info, 0)
                    if (output < 0) {
                        break
                    }
                    if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0 && info.size > 0) {
                        val bytes = ByteArray(info.size)
                        opus.getOutputBuffer(output)?.apply {
                            position(info.offset)
                            get(bytes)
                        }
                        if (sendVoice && running) Core.callAudio(handle, info.presentationTimeUs, bytes)
                    }
                    opus.releaseOutputBuffer(output, false)
                }
            }
        } finally {
            record.stop()
            record.release()
            echo?.release()
            noise?.release()
            opus.stop()
            opus.release()
        }
    }

    /** The front camera into H.264, once the call is connected, video is on and the preview is up. */
    private fun openCamera() {
        if (encoder != null || !connected || !sendVideo || preview == null) {
            return
        }
        if (context.checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
            return
        }
        val id = (if (useRear) backLens else frontLens ?: backLens) ?: return
        val traits = cameras.getCameraCharacteristics(id)
        val sizes = traits.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)?.getOutputSizes(MediaCodec::class.java) ?: return
        size = sizes.filter { it.width * 9 == it.height * 16 && it.width >= 640 }.minByOrNull { it.width }
            ?: sizes.minByOrNull { abs(it.width - 640) + abs(it.height - 360) } ?: return
        val front = traits.get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_FRONT
        val sensor = traits.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0
        rotation = if (front) (sensor + degrees) % 360 else (sensor - degrees + 360) % 360
        val ranges = traits.get(CameraCharacteristics.CONTROL_AE_AVAILABLE_TARGET_FPS_RANGES) ?: emptyArray()
        val fps = ranges.filter { VIDEO_FPS in it }.minByOrNull { it.upper } ?: Range(VIDEO_FPS, VIDEO_FPS)
        val codec = videoEncoder() ?: return
        val input = codec.createInputSurface()
        codec.start()
        encoder = codec
        Thread({ drainVideo(codec, input) }, "keryx-call-video").start()
        sendState()
        val shown = preview ?: return
        try {
            cameras.openCamera(
                id,
                cameraExecutor,
                object : CameraDevice.StateCallback() {
                    override fun onOpened(device: CameraDevice) {
                        if (!sendVideo || !running || encoder !== codec) {
                            device.close()
                            return
                        }
                        camera = device
                        repeat(device, listOf(input, shown), fps)
                    }

                    override fun onDisconnected(device: CameraDevice) {
                        device.close()
                        if (encoder === codec) closeCamera()
                    }

                    override fun onError(
                        device: CameraDevice,
                        error: Int,
                    ) = onDisconnected(device)
                },
            )
        } catch (_: SecurityException) {
            closeCamera()
        }
    }

    private fun videoEncoder(): MediaCodec? {
        for (profile in listOf(
            MediaCodecInfo.CodecProfileLevel.AVCProfileConstrainedBaseline,
            MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline,
        )) {
            val format =
                MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, size.width, size.height).apply {
                    setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                    setInteger(MediaFormat.KEY_BIT_RATE, VIDEO_BITRATE)
                    setInteger(MediaFormat.KEY_FRAME_RATE, VIDEO_FPS)
                    setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 2)
                    setInteger(MediaFormat.KEY_PROFILE, profile)
                    setInteger(MediaFormat.KEY_LEVEL, MediaCodecInfo.CodecProfileLevel.AVCLevel31)
                }
            val codec = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
            try {
                codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                return codec
            } catch (_: MediaCodec.CodecException) {
                codec.release()
            } catch (_: IllegalArgumentException) {
                codec.release()
            }
        }
        return null
    }

    /** Both surfaces, the encoder's and the preview, at the chosen frame rate. */
    private fun repeat(
        device: CameraDevice,
        targets: List<Surface>,
        fps: Range<Int>,
    ) {
        val callback =
            object : CameraCaptureSession.StateCallback() {
                override fun onConfigured(session: CameraCaptureSession) {
                    if (camera !== device) {
                        session.close()
                        return
                    }
                    captureSession = session
                    val request =
                        device.createCaptureRequest(CameraDevice.TEMPLATE_RECORD).apply {
                            targets.forEach { addTarget(it) }
                            set(CaptureRequest.CONTROL_AE_TARGET_FPS_RANGE, fps)
                        }
                    try {
                        session.setRepeatingRequest(request.build(), null, cameraHandler)
                    } catch (_: IllegalStateException) {
                        closeCamera()
                    }
                }

                override fun onConfigureFailed(session: CameraCaptureSession) {
                    if (camera === device) closeCamera()
                }
            }
        try {
            device.createCaptureSession(
                SessionConfiguration(
                    SessionConfiguration.SESSION_REGULAR,
                    targets.map { OutputConfiguration(it) },
                    cameraExecutor,
                    callback,
                ),
            )
        } catch (_: Exception) {
            closeCamera()
        }
    }

    /** Stops the camera; the encoder's own thread then stops and releases it. */
    private fun closeCamera() {
        captureSession?.close()
        captureSession = null
        camera?.close()
        camera = null
        encoder = null
    }

    /** The encoder's output, a keyframe carrying its SPS and PPS in front, as AGENTS.md chose. */
    private fun drainVideo(
        codec: MediaCodec,
        input: Surface,
    ) {
        val info = MediaCodec.BufferInfo()
        var config = ByteArray(0)
        try {
            while (running && encoder === codec) {
                val output = codec.dequeueOutputBuffer(info, 20_000)
                if (output < 0) {
                    continue
                }
                val bytes = ByteArray(info.size)
                codec.getOutputBuffer(output)?.apply {
                    position(info.offset)
                    get(bytes)
                }
                codec.releaseOutputBuffer(output, false)
                if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
                    config = bytes
                } else if (bytes.isNotEmpty()) {
                    val key = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
                    Core.callVideo(handle, info.presentationTimeUs, if (key) config + bytes else bytes, key)
                }
            }
        } catch (_: IllegalStateException) {
            // Stopped under us.
        } finally {
            try {
                codec.stop()
            } catch (_: IllegalStateException) {
                // Already stopped.
            }
            codec.release()
            input.release()
        }
    }

    // ---------------------------------------------------------------------------------------------
    // Receiving
    // ---------------------------------------------------------------------------------------------

    private fun receive() {
        try {
            while (running) {
                val asked = System.nanoTime()
                val frame = Core.callNext(handle, 20)
                decoder.drain()
                if (frame == null) {
                    if (System.nanoTime() - asked < 5_000_000) {
                        Thread.sleep(20)
                    }
                    continue
                }
                when (frame[0].toInt()) {
                    0 -> {
                        val device = String(frame, 1, 16, Charsets.ISO_8859_1)
                        players.getOrPut(device) { CallAudioPlayer(live = true).apply { start() } }.offer(frame.copyOfRange(25, frame.size))
                    }
                    1 -> {
                        decoder.frame(
                            remoteSurface,
                            remoteSize,
                            remoteRotation,
                            ByteBuffer.wrap(frame, 17, 8).long,
                            frame.copyOfRange(25, frame.size),
                        )
                    }
                    2 -> state(wire.parseToJsonElement(String(frame, 1, frame.size - 1, Charsets.UTF_8)).jsonObject)
                    3 -> engine.callEvent(String(frame, 1, frame.size - 1, Charsets.UTF_8))
                    4 -> {
                        val ended = wire.parseToJsonElement(String(frame, 1, frame.size - 1, Charsets.UTF_8)).jsonObject
                        val reason = ended["reason"]?.jsonPrimitive?.content ?: ""
                        closed(reason)
                        engine.send(Command.LeaveCall(chat))
                        return
                    }
                }
            }
        } finally {
            running = false
            decoder.close()
            players.values.forEach(CallAudioPlayer::close)
        }
    }

    private fun state(shown: JsonObject) {
        val state = shown["state"]?.jsonObject ?: return
        val on = state["video"]?.jsonPrimitive?.boolean ?: false
        val width = state["width"]?.jsonPrimitive?.int ?: remoteSize.width
        val height = state["height"]?.jsonPrimitive?.int ?: remoteSize.height
        val turned = state["rotation"]?.jsonPrimitive?.int ?: 0
        remoteSize = Size(width, height)
        remoteRotation = turned
        remoteAspect.value = if (turned % 180 == 0) width.toFloat() / height else height.toFloat() / width
        remoteVideo.value = on
    }
}

/** Both live and replay H.264 frames start an Android decoder at a keyframe. */
private class CallVideoDecoder {
    private var codec: MediaCodec? = null
    private var surface: Surface? = null
    private var size: Size? = null
    private var rotation = -1

    fun frame(
        target: Surface?,
        dimensions: Size,
        angle: Int,
        timestamp: Long,
        bytes: ByteArray,
    ) {
        if (target == null || !target.isValid) {
            close()
            return
        }
        try {
            if (codec == null || surface !== target || rotation != angle || size != dimensions) {
                if (!keyframe(bytes)) return
                close()
                val format =
                    MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, dimensions.width, dimensions.height)
                        .apply { setInteger(MediaFormat.KEY_ROTATION, angle) }
                val decoder = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
                codec = decoder
                decoder.configure(format, target, null, 0)
                decoder.start()
                surface = target
                size = dimensions
                rotation = angle
            }
            val decoder = codec ?: return
            val input = decoder.dequeueInputBuffer(10_000)
            if (input >= 0) {
                decoder.getInputBuffer(input)?.apply {
                    clear()
                    put(bytes)
                }
                decoder.queueInputBuffer(input, 0, bytes.size, timestamp, 0)
            }
        } catch (_: Exception) {
            close()
        }
    }

    fun drain(wait: Long = 0) {
        val decoder = codec ?: return
        val info = MediaCodec.BufferInfo()
        try {
            var timeout = wait
            while (true) {
                val output = decoder.dequeueOutputBuffer(info, timeout)
                timeout = 0
                if (output == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) continue
                if (output < 0) return
                decoder.releaseOutputBuffer(output, true)
            }
        } catch (_: Exception) {
            close()
        }
    }

    fun close() {
        val decoder = codec ?: return
        codec = null
        surface = null
        runCatching { decoder.stop() }
        decoder.release()
    }
}

/** Whether an Annex B access unit holds an IDR slice or an SPS. */
private fun keyframe(bytes: ByteArray): Boolean {
    var at = 0
    while (at + 3 < bytes.size) {
        if (bytes[at].toInt() == 0 && bytes[at + 1].toInt() == 0 && bytes[at + 2].toInt() == 1) {
            val type = bytes[at + 3].toInt() and 0x1f
            if (type == 5 || type == 7) return true
            at += 3
        } else {
            at += 1
        }
    }
    return false
}

/** The same Opus decoder for live and replay. Live audio buffers for network jitter. */
private class CallAudioPlayer(private val live: Boolean) : Thread("keryx-call-play") {
    private val packets = ArrayDeque<ByteArray>()
    private val lock = Object()
    private var depth = if (live) JITTER_START else 1

    @Volatile private var running = true

    fun offer(packet: ByteArray) =
        synchronized(lock) {
            packets.addLast(packet)
            while (packets.size > depth + 5) packets.removeFirst()
            lock.notifyAll()
        }

    fun close() {
        running = false
        interrupt()
    }

    override fun run() {
        val format =
            MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_OPUS, RATE, 1).apply {
                setByteBuffer("csd-0", opusHead())
                setByteBuffer("csd-1", nanoseconds(312L * 1_000_000_000 / RATE))
                setByteBuffer("csd-2", nanoseconds(80_000_000))
            }
        val opus = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS)
        var track: AudioTrack? = null
        try {
            opus.configure(format, null, null, 0)
            opus.start()
            val least = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT)
            val outputTrack =
                AudioTrack.Builder().setAudioAttributes(
                    AudioAttributes.Builder()
                        .setUsage(if (live) AudioAttributes.USAGE_VOICE_COMMUNICATION else AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build(),
                ).setAudioFormat(
                    AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build(),
                ).setBufferSizeInBytes(maxOf(least, FRAME_BYTES * 4))
                    .setTransferMode(AudioTrack.MODE_STREAM).build()
            track = outputTrack
            outputTrack.play()
            val info = MediaCodec.BufferInfo()
            var filling = true
            while (running) {
                val packet =
                    synchronized(lock) {
                        if (filling) {
                            while (running && packets.size < depth) lock.wait(100)
                            filling = false
                        }
                        if (packets.isEmpty()) lock.wait(25)
                        packets.removeFirstOrNull()
                    }
                if (packet == null) {
                    if (live) depth = minOf(depth + 1, JITTER_MOST)
                    filling = true
                    continue
                }
                val input = opus.dequeueInputBuffer(10_000)
                if (input >= 0) {
                    opus.getInputBuffer(input)?.apply {
                        clear()
                        put(packet)
                    }
                    opus.queueInputBuffer(input, 0, packet.size, 0, 0)
                }
                while (running) {
                    val output = opus.dequeueOutputBuffer(info, 5_000)
                    if (output < 0) break
                    val pcm = ByteArray(info.size)
                    opus.getOutputBuffer(output)?.apply {
                        position(info.offset)
                        get(pcm)
                    }
                    opus.releaseOutputBuffer(output, false)
                    outputTrack.write(pcm, 0, pcm.size)
                }
            }
        } catch (_: InterruptedException) {
            // The call or playback ended.
        } catch (_: IllegalStateException) {
            // The decoder or audio route became unavailable.
        } finally {
            track?.let {
                runCatching { it.pause() }
                it.release()
            }
            runCatching { opus.stop() }
            opus.release()
        }
    }
}

/** The Opus header every receiver builds for itself: mono, 48 kHz, 312 samples of pre-skip. */
private fun opusHead(): ByteBuffer =
    ByteBuffer.allocate(19).order(ByteOrder.LITTLE_ENDIAN).apply {
        put("OpusHead".toByteArray(Charsets.US_ASCII))
        put(1)
        put(1)
        putShort(312)
        putInt(RATE)
        putShort(0)
        put(0)
        flip()
    }

private fun nanoseconds(value: Long): ByteBuffer =
    ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).apply {
        putLong(value)
        flip()
    }

/**
 * A SurfaceView for a call. It makes its surface only in a draw pass after it has a size, and Compose
 * lays it out after the pass that added it. On a screen where nothing else changed no pass came, so the
 * surface never did and their video stayed dark. So once it is laid out, it asks for one more pass.
 */
private fun callSurface(
    context: Context,
    callback: SurfaceHolder.Callback,
    overlay: Boolean,
) = SurfaceView(context).apply {
    setZOrderMediaOverlay(overlay)
    holder.addCallback(callback)
    addOnLayoutChangeListener { view, _, _, _, _, _, _, _, _ -> view.post { view.rootView.invalidate() } }
}

private val accent = Color(0xFF4576C4)
private val cameraBackdrop = Color(0xFF1E2833)

@Composable
internal fun callTint() = if (isDark()) Color(0xFF23354C) else Color(0xFFE6EEF9)

private val cameraGlass = Color(0xD910161D)
private val callMic = listOf("M9 5a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0z", "M5 10v1a7 7 0 0 0 14 0v-1M12 18v4")
private val callEnd = listOf("M4 15v-3c4-5 12-5 16 0v3h-4v-2a9 9 0 0 0-8 0v2z")
private val callSlash = listOf("M3 3l18 18")
private val callSpeaker = listOf("M3 9h4l5-4v14l-5-4H3z", "M15 9a4 4 0 0 1 0 6M18 6a8 8 0 0 1 0 12")
private val callEarpiece = listOf("M8 3h8a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M10 6h4M11 18h2")
private val callHeadset = listOf("M3 14v-2a9 9 0 0 1 18 0v2", "M3 13h3v7H4a1 1 0 0 1-1-1zm18 0h-3v7h2a1 1 0 0 0 1-1z")
private val callBluetooth = listOf("M12 3l5 5-5 4 5 4-5 5V3z", "M6 7l11 9M6 17l11-9")

internal enum class CallAudioRoute(val label: Int, val icon: List<String>, val headset: Boolean = false) {
    Earpiece(R.string.call_earpiece, callEarpiece),
    Speaker(R.string.call_speaker, callSpeaker),
    Wired(R.string.call_headset, callHeadset, headset = true),
    Bluetooth(R.string.call_bluetooth, callBluetooth, headset = true),
}

private fun audioRouteOf(device: AudioDeviceInfo): CallAudioRoute? =
    when (device.type) {
        AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> CallAudioRoute.Earpiece
        AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> CallAudioRoute.Speaker
        AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_USB_HEADSET -> CallAudioRoute.Wired
        AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLE_HEADSET, AudioDeviceInfo.TYPE_HEARING_AID -> CallAudioRoute.Bluetooth
        else -> null
    }

private val callFlip =
    listOf(
        "M8 6l2-2h4l2 2h3a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z",
        "M9 12a3 3 0 0 1 6-1m-6 4a3 3 0 0 0 6-1",
        "M15 9v2h-2m-4 6v-2h2",
    )

/** Camera2 draws to the preview alone until the participant joins. */
private fun previewSurface(context: Context): SurfaceView =
    callSurface(
        context,
        object : SurfaceHolder.Callback {
            private var active: SurfaceHolder? = null
            private var camera: CameraDevice? = null
            private var capture: CameraCaptureSession? = null

            override fun surfaceCreated(holder: SurfaceHolder) {
                if (context.checkSelfPermission(Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) return
                active = holder
                val manager = context.getSystemService(CameraManager::class.java) ?: return
                runCatching {
                    val id = frontCamera(manager) ?: return
                    manager.openCamera(
                        id,
                        context.mainExecutor,
                        object : CameraDevice.StateCallback() {
                            override fun onOpened(device: CameraDevice) {
                                if (active !== holder || !holder.surface.isValid) {
                                    device.close()
                                    return
                                }
                                camera = device
                                val target = holder.surface
                                val callback =
                                    object : CameraCaptureSession.StateCallback() {
                                        override fun onConfigured(session: CameraCaptureSession) {
                                            if (camera !== device) {
                                                session.close()
                                                return
                                            }
                                            capture = session
                                            runCatching {
                                                val request =
                                                    device.createCaptureRequest(
                                                        CameraDevice.TEMPLATE_PREVIEW,
                                                    ).apply { addTarget(target) }
                                                session.setRepeatingRequest(request.build(), null, null)
                                            }.onFailure { session.close() }
                                        }

                                        override fun onConfigureFailed(session: CameraCaptureSession) = session.close()
                                    }
                                runCatching {
                                    device.createCaptureSession(
                                        SessionConfiguration(
                                            SessionConfiguration.SESSION_REGULAR,
                                            listOf(OutputConfiguration(target)),
                                            context.mainExecutor,
                                            callback,
                                        ),
                                    )
                                }.onFailure { device.close() }
                            }

                            override fun onDisconnected(device: CameraDevice) = device.close()

                            override fun onError(
                                device: CameraDevice,
                                error: Int,
                            ) = device.close()
                        },
                    )
                }
            }

            override fun surfaceChanged(
                holder: SurfaceHolder,
                format: Int,
                width: Int,
                height: Int,
            ) = Unit

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                active = null
                capture?.close()
                capture = null
                camera?.close()
                camera = null
            }
        },
        false,
    )

private fun cameraFacing(
    manager: CameraManager,
    facing: Int,
): String? =
    manager.cameraIdList.firstOrNull {
        manager.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == facing
    }

private fun frontCamera(manager: CameraManager): String? =
    cameraFacing(manager, CameraCharacteristics.LENS_FACING_FRONT) ?: manager.cameraIdList.firstOrNull()

@Composable
internal fun IncomingCall(
    peer: String?,
    name: String,
    recordingRequested: Boolean,
    onAnswer: () -> Unit,
    onDecline: () -> Unit,
) {
    val colors = ink()
    FootSheet(onClose = {}, divided = false) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
            Row(
                Modifier.padding(top = 6.dp, bottom = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Avatar(peer, name, 50.dp)
                Column {
                    BidiLabel(bidiName(name), color = colors.text, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                    Text(stringResource(R.string.call_incoming), color = colors.muted, fontSize = 13.sp)
                }
            }
            if (recordingRequested) {
                RecordingNotice(R.string.call_record_requested)
            }
            Row(
                Modifier.fillMaxWidth().padding(top = 10.dp, bottom = 2.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                CallAction(stringResource(R.string.decline), colors.danger, Modifier.weight(1f), onDecline)
                CallPrimaryAction(stringResource(R.string.answer), Modifier.weight(1f), onAnswer)
            }
        }
    }
}

@Composable
internal fun CallPreviewScreen(
    preview: CallPreview,
    name: String,
    local: String?,
    ownName: String,
    onBack: () -> Unit,
    onMicrophone: (Boolean) -> Unit,
    onCamera: (Boolean) -> Unit,
    onJoin: () -> Unit,
) {
    val colors = ink()
    Bars(colors.page, isDark())
    BackHandler(onBack = onBack)
    Column(Modifier.fillMaxSize().background(colors.page).safeDrawingPadding()) {
        CallHeader(stringResource(if (preview.incoming == null) R.string.call_title else R.string.call_before_join), name, onBack)
        Column(
            Modifier.fillMaxSize().padding(start = 14.dp, end = 14.dp, top = 10.dp, bottom = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(
                Modifier.weight(1f).fillMaxWidth().clip(RoundedCornerShape(16.dp))
                    .background(if (preview.camera) cameraBackdrop else kit().ground),
                contentAlignment = Alignment.Center,
            ) {
                if (preview.camera) {
                    AndroidView(::previewSurface, Modifier.fillMaxSize())
                    CameraLabel(
                        stringResource(R.string.call_local_preview),
                        Modifier.align(Alignment.TopStart).padding(12.dp),
                    )
                } else {
                    Avatar(local, ownName, 84.dp)
                }
                Row(
                    Modifier.align(Alignment.BottomCenter).padding(bottom = 14.dp),
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    PreviewControl(
                        callMic,
                        stringResource(if (preview.microphone) R.string.call_mic_on else R.string.call_mic_off),
                        off = !preview.microphone,
                        cameraOn = preview.camera,
                    ) { onMicrophone(!preview.microphone) }
                    PreviewControl(
                        Glyphs.video,
                        stringResource(if (preview.camera) R.string.call_camera_on else R.string.call_camera_off),
                        off = !preview.camera,
                        cameraOn = preview.camera,
                    ) { onCamera(!preview.camera) }
                }
            }
            if (preview.incoming == null) {
                RecordingSwitch(name, preview.record, onChange = { preview.record = it })
            } else if (preview.recordingRequested) {
                RecordingNotice(R.string.call_will_record)
            }
            val action =
                if (preview.incoming == null) {
                    if (preview.record) R.string.call_start_recording else R.string.call_start
                } else {
                    if (preview.recordingRequested) R.string.call_join_recording else R.string.call_join
                }
            CallPrimaryAction(stringResource(action), Modifier.fillMaxWidth(), onJoin)
        }
    }
}

@Composable
private fun RecordingNotice(title: Int) {
    val colors = ink()
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(callTint())
            .padding(horizontal = 12.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(Modifier.padding(top = 2.dp)) { LockMark(accentText()) }
        Column {
            Text(stringResource(title), color = colors.text, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
            Text(stringResource(R.string.call_record_access), color = colors.text, fontSize = 13.sp)
        }
    }
}

@Composable
private fun RecordingSwitch(
    name: String,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
) {
    val colors = ink()
    val recordThis = stringResource(R.string.call_record_this)
    Column {
        Row(
            Modifier.fillMaxWidth().heightIn(min = 63.dp).toggleable(checked, role = Role.Switch, onValueChange = onChange)
                .padding(horizontal = 2.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Column(Modifier.weight(1f)) {
                Text(recordThis, color = colors.text, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                Text(stringResource(R.string.call_record_agree, name), color = colors.muted, fontSize = 13.sp)
            }
            Toggle(checked, enabled = true)
        }
        Box(Modifier.fillMaxWidth().height(1.dp).background(colors.line))
    }
}

@Composable
internal fun CallScreen(
    session: CallSession,
    peer: String?,
    name: String,
    microphone: (Boolean) -> Unit,
    video: (Boolean) -> Unit,
    say: (String) -> Unit,
    hangUp: () -> Unit,
) {
    val colors = ink()
    Bars(colors.page, isDark())
    var panel by remember(session) { mutableStateOf(false) }
    var confirm by remember(session) { mutableStateOf(false) }
    var showAudio by remember(session) { mutableStateOf(false) }
    var draft by remember(session) { mutableStateOf("") }
    var seconds by remember(session) { mutableStateOf(0L) }
    val startedAt = session.startedAt
    LaunchedEffect(startedAt) {
        if (startedAt == null) return@LaunchedEffect
        while (true) {
            val elapsed = SystemClock.elapsedRealtime() - startedAt
            seconds = elapsed / 1000
            delay(1000 - elapsed % 1000)
        }
    }
    val hidePanel = { panel = false }
    val requestHangUp = { if (panel) confirm = true else hangUp() }
    Box(Modifier.fillMaxSize().background(colors.page).safeDrawingPadding().imePadding()) {
        if (session.waitingForPeer) {
            Column(Modifier.fillMaxSize()) {
                CallHeader(stringResource(R.string.call_title), "")
                Column(
                    Modifier.weight(1f).fillMaxWidth().background(kit().ground).padding(12.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterVertically),
                ) {
                    Avatar(peer, name, 84.dp)
                    BidiLabel(bidiName(name), color = colors.text, fontSize = 21.sp, fontWeight = FontWeight.Bold)
                    Text(
                        stringResource(if (session.ready) R.string.call_ringing else R.string.connecting),
                        color = colors.muted,
                        fontSize = 13.sp,
                    )
                }
                Box(Modifier.fillMaxWidth().padding(14.dp), contentAlignment = Alignment.Center) {
                    CallAction(stringResource(R.string.call_cancel), colors.danger, Modifier.widthIn(min = 140.dp), hangUp)
                }
            }
        } else {
            Column(Modifier.fillMaxSize()) {
                val status =
                    if (startedAt == null) {
                        stringResource(R.string.connecting)
                    } else {
                        callTime(seconds)
                    }
                CallHeader(name, status, peer = peer, recording = session.recordingStatus)
                BoxWithConstraints(Modifier.weight(1f).fillMaxWidth()) {
                    val panelHeight = minOf(if (maxWidth < 375.dp) 194.dp else 216.dp, maxHeight / 2)
                    Column(Modifier.fillMaxSize()) {
                        CallStage(session, peer, name, Modifier.weight(1f))
                        if (panel) {
                            CallTranscript(
                                session.texts,
                                Modifier.height(panelHeight),
                                compact = panelHeight < 104.dp,
                                onClose = hidePanel,
                            )
                        }
                    }
                }
                Row(
                    Modifier.fillMaxWidth().padding(start = 4.dp, end = 4.dp, top = 6.dp),
                    horizontalArrangement = Arrangement.SpaceEvenly,
                ) {
                    val micOn = session.microphoneOn.value
                    val cameraOn = session.videoOn.value
                    CallControl(
                        callMic,
                        stringResource(if (micOn) R.string.call_mic else R.string.call_mic_off),
                        Modifier.weight(1f),
                        off = !micOn,
                    ) {
                        microphone(!micOn)
                    }
                    CallControl(
                        Glyphs.video,
                        stringResource(if (cameraOn) R.string.call_camera else R.string.call_camera_off),
                        Modifier.weight(1f),
                        off = !cameraOn,
                    ) { video(!cameraOn) }
                    CallControl(
                        session.audioOutput.icon,
                        stringResource(session.audioOutput.label),
                        Modifier.weight(1f),
                    ) { showAudio = true }
                    CallControl(Glyphs.chat, stringResource(R.string.call_chat), Modifier.weight(1f), selected = panel) { panel = !panel }
                    CallControl(callEnd, stringResource(R.string.call_hang_up), Modifier.weight(1f), danger = true, onClick = requestHangUp)
                }
                if (panel) {
                    CallComposer(draft, { draft = it }, session.ready) {
                        say(draft.trim())
                        draft = ""
                    }
                }
            }
        }
        if (showAudio) {
            CallAudioSheet(session, onClose = { showAudio = false })
        }
        if (confirm) {
            AskDialog(
                title = stringResource(R.string.call_end_question),
                body = null,
                onCancel = { confirm = false },
                acts =
                    listOf(
                        DialogAct(stringResource(R.string.call_keep)) { confirm = false },
                        DialogAct(stringResource(R.string.call_hang_up), red = true, onClick = hangUp),
                    ),
            )
        }
    }
}

internal fun callSummary(bubble: Bubble): Int? =
    when {
        bubble.callOutcome == 0 && bubble.callDeclined && !bubble.mine -> R.string.call_declined
        bubble.callOutcome == 0 -> R.string.call_canceled
        bubble.callOutcome == 1 -> R.string.call_chat_title
        else -> null
    }

private val callPause = listOf("M9 5v14M15 5v14")

@Composable
internal fun CallPlayMark(
    color: Color,
    iconSize: androidx.compose.ui.unit.Dp,
) {
    Canvas(Modifier.size(iconSize)) {
        val unit = size.width / 24f
        drawPath(
            Path().apply {
                moveTo(8 * unit, 5 * unit)
                lineTo(20 * unit, 12 * unit)
                lineTo(8 * unit, 19 * unit)
                close()
            },
            color,
        )
    }
}

private data class ReplayFrame(
    val track: Int,
    val device: String,
    val at: Long,
    val capture: Long,
    val bytes: ByteArray,
)

private fun recordingFrames(
    file: ByteArray,
    start: Long,
): List<ReplayFrame> {
    val input = ByteBuffer.wrap(file)
    val frames = ArrayList<ReplayFrame>()
    val anchors = HashMap<String, Pair<Long, Long>>()
    try {
        while (input.remaining() >= 47) {
            val track = input.get().toInt()
            val identity = ByteArray(26)
            input.get(identity)
            val device = String(identity, Charsets.US_ASCII)
            val relayAt = input.long - start
            val capturedAt = input.long
            val length = input.int
            if (length < 0 || length > input.remaining()) return emptyList()
            val bytes = ByteArray(length)
            input.get(bytes)
            if (track !in 0..2 || capturedAt < 0) continue
            val position =
                if (track == 2) {
                    relayAt
                } else {
                    val (firstRelay, firstCapture) = anchors.getOrPut(device) { relayAt to capturedAt }
                    firstRelay + (capturedAt - firstCapture) / 1000
                }
            frames.add(ReplayFrame(track, device, position.coerceAtLeast(0), capturedAt, bytes))
        }
    } finally {
        file.fill(0)
    }
    return frames.sortedWith(compareBy<ReplayFrame> { it.at }.thenByDescending { it.track })
}

private class ReplayCamera(private val surfaceReady: () -> Unit) {
    private val decoder = CallVideoDecoder()
    var visible by mutableStateOf(false)
        private set
    var aspect by mutableStateOf(16f / 9f)
        private set
    private var size = Size(640, 360)
    private var rotation = 0
    private var shown: String? = null

    @Volatile private var surface: Surface? = null
    val holder =
        object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                surface = holder.surface
                surfaceReady()
            }

            override fun surfaceChanged(
                holder: SurfaceHolder,
                format: Int,
                width: Int,
                height: Int,
            ) = Unit

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                surface = null
            }
        }

    fun update(frame: ReplayFrame) {
        if (frame.track == 2) {
            val state = runCatching { wire.parseToJsonElement(frame.bytes.toString(Charsets.UTF_8)).jsonObject }.getOrNull() ?: return
            val on = state["video"]?.jsonPrimitive?.boolean ?: false
            if (!on) {
                if (shown == frame.device) reset()
                return
            }
            size =
                Size(
                    state["width"]?.jsonPrimitive?.int?.coerceIn(1, 4096) ?: size.width,
                    state["height"]?.jsonPrimitive?.int?.coerceIn(1, 4096) ?: size.height,
                )
            val angle = state["rotation"]?.jsonPrimitive?.int ?: 0
            rotation = if (angle in listOf(0, 90, 180, 270)) angle else 0
            aspect = if (rotation % 180 == 0) size.width.toFloat() / size.height else size.height.toFloat() / size.width
            return
        }
        if (shown != frame.device) {
            if (!keyframe(frame.bytes)) return
            decoder.close()
            shown = frame.device
            visible = true
        }
        decoder.frame(surface, size, rotation, frame.capture, frame.bytes)
        decoder.drain()
    }

    fun reset() {
        decoder.close()
        shown = null
        visible = false
    }

    fun drain(wait: Long = 0) = decoder.drain(wait)
}

private class CallReplay(
    private val frames: List<ReplayFrame>,
    private val own: Set<String>,
    duration: Long,
    autoPlay: Boolean,
) {
    val remote = ReplayCamera(::refreshVideo)
    val local = ReplayCamera(::refreshVideo)
    private val refresh = java.util.concurrent.atomic.AtomicBoolean(false)
    val duration = maxOf(duration, frames.lastOrNull()?.at ?: 0, 1)
    var position by mutableStateOf(0L)
        private set
    var playing by mutableStateOf(autoPlay)
        private set
    private val wake = Semaphore(0)
    private val destination = AtomicLong(0)

    @Volatile private var running = true
    private val audio = HashMap<String, CallAudioPlayer>()
    private val playback = Thread(::play, "keryx-call-replay")

    fun start() = playback.start()

    private fun refreshVideo() {
        refresh.set(true)
        wake.release()
    }

    fun toggle() {
        if (!playing && position >= duration) seek(0)
        playing = !playing
        wake.release()
    }

    fun seek(to: Long) {
        val target = to.coerceIn(0, duration)
        position = target
        destination.set(target)
        wake.release()
    }

    fun close() {
        running = false
        playback.interrupt()
    }

    private fun stopAudio() {
        audio.values.forEach(CallAudioPlayer::close)
        audio.clear()
    }

    private fun camera(frame: ReplayFrame) = if (frame.device in own) local else remote

    private fun play() {
        var index = 0
        var base = SystemClock.elapsedRealtime()
        var inMotion = false
        try {
            while (running) {
                val seek = destination.getAndSet(-1)
                if (seek >= 0) {
                    stopAudio()
                    index = seekVideo(seek)
                    base = SystemClock.elapsedRealtime() - seek
                }
                if (refresh.getAndSet(false)) seekVideo(position)
                if (!playing) {
                    if (inMotion) {
                        stopAudio()
                        inMotion = false
                    }
                    wake.acquire()
                    continue
                }
                if (!inMotion) {
                    base = SystemClock.elapsedRealtime() - position
                    inMotion = true
                }
                val now = (SystemClock.elapsedRealtime() - base).coerceIn(0, duration)
                while (index < frames.size && frames[index].at <= now) {
                    val frame = frames[index++]
                    if (frame.track == 0) {
                        audio.getOrPut(frame.device) { CallAudioPlayer(live = false).apply { start() } }.offer(frame.bytes)
                    } else {
                        camera(frame).update(frame)
                    }
                }
                remote.drain()
                local.drain()
                position = now
                if (now >= duration) {
                    playing = false
                } else {
                    val delay = if (index < frames.size) (frames[index].at - now).coerceIn(1, 30) else 30
                    wake.tryAcquire(delay, java.util.concurrent.TimeUnit.MILLISECONDS)
                }
            }
        } catch (_: InterruptedException) {
            // The detail was closed.
        } finally {
            stopAudio()
            remote.reset()
            local.reset()
        }
    }

    private fun seekVideo(target: Long): Int {
        val limit = frames.indexOfFirst { it.at > target }.let { if (it == -1) frames.size else it }
        for (chosen in listOf(remote, local)) {
            chosen.reset()
            val key =
                (limit - 1 downTo 0).firstOrNull {
                    val frame = frames[it]
                    frame.track == 1 && camera(frame) === chosen && keyframe(frame.bytes)
                } ?: continue
            val config =
                (key - 1 downTo 0).firstOrNull {
                    frames[it].track == 2 && frames[it].device == frames[key].device
                }
            if (config != null) chosen.update(frames[config])
            for (at in key until limit) {
                val frame = frames[at]
                if (frame.track != 0 && camera(frame) === chosen) chosen.update(frame)
            }
            chosen.drain(10_000)
        }
        return frames.indexOfFirst { it.at >= target }.let { if (it == -1) frames.size else it }
    }
}

@Composable
internal fun callTime(seconds: Long): String {
    val locale = LocalConfiguration.current.locales[0]
    return String.format(locale, "%d:%02d", seconds / 60, seconds % 60)
}

@Composable
internal fun CallDetailScreen(
    bubble: Bubble,
    peer: String?,
    name: String,
    events: List<ShownCallEvent>?,
    autoPlay: Boolean,
    loadRecording: suspend () -> ByteArray?,
    removeRecording: suspend () -> Boolean,
    onBack: () -> Unit,
) {
    val colors = ink()
    Bars(colors.page, isDark())
    val missed = bubble.callOutcome == 0
    val recordingStart = events?.firstOrNull { it.kind == 6 }?.at
    val start =
        events?.firstOrNull { it.kind == 0 && it.account != null && it.mine != bubble.mine }?.at
            ?: recordingStart
            ?: bubble.at
    val end = events?.lastOrNull { it.kind == 4 }?.at
    val duration = end?.let { callTime((it - start).coerceAtLeast(0) / 1000) }
    val status = if (missed) callSummary(bubble) ?: R.string.call_missed else R.string.call_ended
    val summary = if (missed) timeOf(bubble.at) else duration
    var confirmRemoval by remember(bubble.seq) { mutableStateOf(false) }
    var removing by remember(bubble.seq) { mutableStateOf(false) }
    var removedByMe by remember(bubble.seq) { mutableStateOf(false) }
    var removalFailed by remember(bubble.seq) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val recorded = bubble.callRecordingMillis.takeUnless { removedByMe }
    var replay by remember(bubble.seq, bubble.at, recorded) { mutableStateOf<CallReplay?>(null) }
    var failed by remember(bubble.seq, bubble.at, recorded) { mutableStateOf(false) }
    val keys = events?.count { it.kind == 5 } ?: 0
    LaunchedEffect(recorded, recordingStart, keys) {
        if (recorded != null && recordingStart != null && keys > 0 && replay == null) {
            val frames = loadRecording()?.let { recordingFrames(it, recordingStart) }.orEmpty()
            if (frames.isEmpty()) {
                failed = true
            } else {
                failed = false
                val own = events.orEmpty().asSequence().filter { it.mine }.map { it.device }.toSet()
                replay = CallReplay(frames, own, recorded, autoPlay)
            }
        } else if (recorded != null && events != null && keys == 0) {
            failed = true
        }
    }
    val playback = replay
    DisposableEffect(playback) {
        playback?.start()
        onDispose { playback?.close() }
    }
    val lines = events.orEmpty().filter { it.kind == 3 }
    val active =
        if (playback != null) {
            lines.indexOfLast { (it.at - (recordingStart ?: start)).coerceAtLeast(0) <= playback.position }
        } else {
            -1
        }
    val scroll = rememberLazyListState()
    LaunchedEffect(active) {
        if (active >= 0 && scroll.layoutInfo.visibleItemsInfo.none { it.index == active }) scroll.scrollToItem(active)
    }
    BackHandler(onBack = onBack)
    Column(
        Modifier.fillMaxSize().background(colors.page).safeDrawingPadding()
            .pointerInput(Unit) { awaitPointerEventScope { while (true) awaitPointerEvent() } },
    ) {
        CallHeader(
            stringResource(if (missed) R.string.call_missed else R.string.call_title),
            name,
            onBack,
            peer,
            trailing = {
                if (recorded != null && !removing) {
                    IconButton(stringResource(R.string.call_remove_recording), { confirmRemoval = true }) {
                        Glyph(Glyphs.trash, colors.muted, 20.dp)
                    }
                }
            },
        )
        if (removalFailed && recorded != null) {
            CallDetailSummary(stringResource(R.string.call_record_remove_failed))
        }
        when {
            playback != null -> ReplayPlayer(playback, peer, name)
            recorded != null -> CallDetailSummary(stringResource(if (failed) R.string.call_record_failed else R.string.chat_loading))
            else ->
                CallDetailSummary(
                    if (summary != null) stringResource(R.string.call_summary, stringResource(status), summary) else stringResource(status),
                )
        }
        if (!missed) {
            Row(Modifier.height(46.dp).padding(start = 16.dp, end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(stringResource(R.string.call_chat_title), color = colors.text, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
            }
            LazyColumn(
                Modifier.fillMaxWidth().weight(1f).background(kit().ground),
                contentPadding = PaddingValues(10.dp),
                state = scroll,
                verticalArrangement = Arrangement.spacedBy(7.dp),
            ) {
                if (events == null) {
                    item { Text(stringResource(R.string.chat_loading), color = colors.muted, fontSize = 13.sp) }
                } else {
                    items(lines.size, key = { lines[it].n }) { index ->
                        val line = lines[index]
                        val at = (line.at - (recordingStart ?: start)).coerceAtLeast(0)
                        CallDetailText(
                            line,
                            name,
                            callTime(at / 1000),
                            active = index == active,
                            onSeek = playback?.let { { it.seek(at) } },
                        )
                    }
                }
            }
        }
    }
    if (confirmRemoval && recorded != null) {
        AskDialog(
            title = stringResource(R.string.call_remove_recording_question),
            body = null,
            onCancel = { confirmRemoval = false },
            acts =
                listOf(
                    DialogAct(stringResource(R.string.chat_cancel)) { confirmRemoval = false },
                    DialogAct(stringResource(R.string.call_remove_recording), red = true) {
                        confirmRemoval = false
                        removing = true
                        removalFailed = false
                        scope.launch {
                            val removed = removeRecording()
                            removing = false
                            if (removed) removedByMe = true else removalFailed = true
                        }
                    },
                ),
        )
    }
}

@Composable
private fun CallDetailSummary(text: String) {
    Text(
        text,
        Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = 8.dp, bottom = 14.dp),
        color = ink().muted,
        fontSize = 13.sp,
        textAlign = TextAlign.Center,
    )
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ReplayPlayer(
    replay: CallReplay,
    peer: String?,
    name: String,
) {
    val colors = ink()
    Column(Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, bottom = 6.dp)) {
        val configuration = LocalConfiguration.current
        val stageHeight = if (configuration.screenWidthDp < 375) 245.dp else 251.dp
        Box(
            Modifier.fillMaxWidth().height(
                minOf(stageHeight, (configuration.screenHeightDp / 2).dp),
            ).clip(RoundedCornerShape(16.dp)).background(kit().ground),
        ) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                AndroidView(
                    { callSurface(it, replay.remote.holder, false) },
                    Modifier.fillMaxWidth().aspectRatio(replay.remote.aspect, matchHeightConstraintsFirst = true),
                )
                if (!replay.remote.visible) {
                    Box(Modifier.fillMaxSize().background(kit().ground), contentAlignment = Alignment.Center) {
                        Avatar(peer, name, 84.dp)
                    }
                }
                if (replay.local.visible) {
                    Box(
                        Modifier.align(Alignment.BottomEnd).padding(9.dp).size(91.dp, 125.dp)
                            .clip(RoundedCornerShape(12.dp)),
                    ) {
                        AndroidView({ callSurface(it, replay.local.holder, true) }, Modifier.fillMaxSize())
                        CameraLabel(stringResource(R.string.call_you), Modifier.align(Alignment.BottomStart).padding(5.dp))
                    }
                }
            }
        }
        CompositionLocalProvider(LocalLayoutDirection provides LayoutDirection.Ltr) {
            Row(
                Modifier.fillMaxWidth().height(52.dp).padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                val control = stringResource(if (replay.playing) R.string.call_pause else R.string.call_play)
                Box(
                    Modifier.size(44.dp).clip(CircleShape).background(accent)
                        .semantics { contentDescription = control }
                        .clickable(role = Role.Button, onClick = replay::toggle),
                    contentAlignment = Alignment.Center,
                ) {
                    if (replay.playing) Glyph(callPause, Color.White, 20.dp) else CallPlayMark(Color.White, 20.dp)
                }
                val positionLabel = stringResource(R.string.call_playback_position)
                val progress = replay.position.toFloat() / replay.duration
                val played = accentText()
                Slider(
                    value = progress,
                    onValueChange = { replay.seek((it * replay.duration).toLong()) },
                    modifier = Modifier.weight(1f).semantics { contentDescription = positionLabel },
                    thumb = { Box(Modifier.size(9.dp)) },
                    track = {
                        Canvas(Modifier.fillMaxWidth().height(9.dp)) {
                            val start = Offset(0f, center.y)
                            val end = Offset(size.width, center.y)
                            val thumbCenter = Offset(size.width * progress, center.y)
                            val thickness = 3.dp.toPx()
                            drawLine(colors.line, start, end, thickness, StrokeCap.Round)
                            if (progress > 0f) {
                                drawLine(played, start, thumbCenter, thickness, StrokeCap.Round)
                            }
                            drawCircle(played, radius = 4.5.dp.toPx(), center = thumbCenter)
                        }
                    },
                )
                Text(
                    "${callTime(replay.position / 1000)} / ${callTime(replay.duration / 1000)}",
                    color = colors.muted,
                    fontSize = 12.sp,
                )
            }
        }
    }
}

@Composable
private fun CallDetailText(
    line: ShownCallEvent,
    peerName: String,
    time: String,
    active: Boolean,
    onSeek: (() -> Unit)?,
) {
    val colors = ink()
    val dark = isDark()
    val ownOnDark = line.mine && dark
    val quiet = if (line.mine) sentMessageQuiet(dark) else colors.muted
    val shape = RoundedCornerShape(14.dp)
    Row(
        Modifier.fillMaxWidth(),
        horizontalArrangement = if (line.mine) Arrangement.End else Arrangement.Start,
    ) {
        Column(
            Modifier.widthIn(max = (LocalConfiguration.current.screenWidthDp * 0.78f).dp)
                .clip(shape).background(if (line.mine) sentMessageFill(dark) else kit().other)
                .then(if (active) Modifier.border(1.dp, accentText(), shape) else Modifier)
                .then(if (onSeek != null) Modifier.clickable(role = Role.Button, onClick = onSeek) else Modifier)
                .heightIn(min = 45.dp).padding(horizontal = 10.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                BidiLabel(
                    bidiName(if (line.mine) stringResource(R.string.call_you) else peerName),
                    color = if (ownOnDark) Color.White else accentText(),
                    fontSize = 12.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Text(time, color = quiet, fontSize = 12.sp)
            }
            Text(
                line.text ?: stringResource(R.string.chat_cant_open),
                color = if (ownOnDark) Color.White else colors.text,
                fontSize = 15.sp,
                style = TextStyle(textDirection = TextDirection.Content),
            )
        }
    }
}

@Composable
private fun CallHeader(
    title: String,
    subtitle: String,
    onBack: (() -> Unit)? = null,
    peer: String? = null,
    recording: Int? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val colors = ink()
    Row(
        Modifier.fillMaxWidth().height(64.dp).padding(start = if (onBack == null) 16.dp else 4.dp, end = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (onBack != null) {
            IconButton(stringResource(R.string.back), onBack, 48.dp) {
                BackMark(colors.text, LocalLayoutDirection.current == LayoutDirection.Rtl)
            }
        }
        if (peer != null) {
            Avatar(peer, if (onBack != null) subtitle else title, 44.dp)
        }
        Column(Modifier.weight(1f).padding(start = if (peer == null) 4.dp else 8.dp)) {
            BidiLabel(
                bidiName(title),
                color = colors.text,
                fontSize = 17.sp,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (subtitle.isNotEmpty()) {
                Text(
                    subtitle,
                    color = colors.muted,
                    fontSize = 13.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        val label =
            when (recording) {
                6 -> R.string.call_recording
                7 -> R.string.call_record_limit
                9 -> R.string.call_record_failed
                else -> null
            }
        if (label != null) {
            Row(
                Modifier.padding(start = 6.dp, end = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                if (recording == 6) Box(Modifier.size(7.dp).clip(CircleShape).background(colors.danger))
                Text(stringResource(label), color = colors.danger, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            }
        }
        trailing?.invoke()
    }
}

@Composable
private fun CallStage(
    session: CallSession,
    peer: String?,
    name: String,
    modifier: Modifier,
) {
    val colors = ink()
    BoxWithConstraints(
        modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, bottom = 8.dp)
            .clip(RoundedCornerShape(16.dp)).background(if (session.remoteVideo.value) cameraBackdrop else kit().ground),
        contentAlignment = Alignment.Center,
    ) {
        if (session.remoteVideo.value) {
            AndroidView(
                { callSurface(it, session.remoteHolder, false) },
                Modifier.fillMaxWidth().aspectRatio(session.remoteAspect.value, matchHeightConstraintsFirst = true),
            )
        } else {
            val showLabel = maxHeight >= 82.dp
            val avatarSize = minOf(84.dp, if (showLabel) maxHeight - 29.dp else maxHeight)
            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp)) {
                if (avatarSize >= 24.dp) Avatar(peer, name, avatarSize)
                if (showLabel) Text(stringResource(R.string.call_camera_off), color = colors.muted, fontSize = 13.sp)
            }
        }
        if (session.videoOn.value && maxHeight >= 76.dp) {
            val shape = RoundedCornerShape(12.dp)
            val insetHeight = minOf(125.dp, maxHeight - 18.dp)
            Box(
                Modifier.align(Alignment.BottomEnd).padding(9.dp).size(insetHeight * (91f / 125f), insetHeight)
                    .clip(shape).border(1.dp, Color.White.copy(alpha = 0.4f), shape).background(cameraBackdrop),
            ) {
                AndroidView({ callSurface(it, session.previewHolder, true) }, Modifier.fillMaxSize())
                if (session.canFlip) {
                    val label = stringResource(R.string.call_switch_camera)
                    Box(
                        Modifier.align(Alignment.TopEnd).padding(2.dp).size(44.dp)
                            .semantics { contentDescription = label }.clickable(role = Role.Button, onClick = session::flip),
                        contentAlignment = Alignment.Center,
                    ) {
                        Box(Modifier.size(32.dp).clip(CircleShape).background(cameraGlass), contentAlignment = Alignment.Center) {
                            Glyph(callFlip, Color.White, 16.dp)
                        }
                    }
                }
                CameraLabel(stringResource(R.string.call_you), Modifier.align(Alignment.BottomStart).padding(5.dp))
            }
        }
    }
}

@Composable
private fun CallAudioSheet(
    session: CallSession,
    onClose: () -> Unit,
) {
    val colors = ink()
    FootSheet(onClose, divided = false) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
            Row(Modifier.height(46.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(
                    stringResource(R.string.call_audio_output),
                    Modifier.weight(1f),
                    color = colors.text,
                    fontSize = 16.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                IconButton(stringResource(R.string.call_close), onClose) { Glyph(Glyphs.cross, colors.muted, 18.dp) }
            }
            for (route in session.audioChoices) {
                CallAudioOption(route.icon, stringResource(route.label), route == session.audioOutput) {
                    session.output(route)
                    onClose()
                }
            }
        }
    }
}

@Composable
private fun CallAudioOption(
    icon: List<String>,
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val color = if (selected) accentText() else ink().text
    Row(
        Modifier.fillMaxWidth().heightIn(min = 48.dp).clip(RoundedCornerShape(8.dp))
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Glyph(icon, color, 20.dp)
        Text(label, Modifier.weight(1f), color = color, fontSize = 15.sp)
        if (selected) Glyph(Glyphs.check, color, 19.dp)
    }
}

@Composable
private fun CallTranscript(
    messages: List<ShownCallEvent>,
    modifier: Modifier,
    compact: Boolean,
    onClose: () -> Unit,
) {
    val colors = ink()
    val scroll = rememberLazyListState()
    LaunchedEffect(messages.size) {
        if (messages.isNotEmpty()) scroll.scrollToItem(messages.lastIndex)
    }
    Column(modifier.fillMaxWidth()) {
        Box(Modifier.fillMaxWidth().height(1.dp).background(colors.line))
        Row(
            Modifier.fillMaxWidth().height(if (compact) 32.dp else 46.dp).padding(start = 16.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                stringResource(R.string.call_chat_title),
                Modifier.weight(1f),
                color = colors.text,
                fontSize = 16.sp,
                fontWeight = FontWeight.SemiBold,
            )
            IconButton(stringResource(R.string.call_hide_chat), onClose) { Glyph(Glyphs.cross, colors.muted, 18.dp) }
        }
        LazyColumn(
            Modifier.fillMaxWidth().weight(1f).background(kit().ground).padding(horizontal = 8.dp),
            state = scroll,
            verticalArrangement = Arrangement.spacedBy(4.dp, Alignment.Bottom),
        ) {
            items(messages, key = { it.n }) { line ->
                CallChatBubble(line)
            }
        }
    }
}

@Composable
private fun CallComposer(
    text: String,
    onText: (String) -> Unit,
    ready: Boolean,
    send: () -> Unit,
) {
    val colors = ink()
    val canSend = ready && text.isNotBlank()
    Row(
        Modifier.fillMaxWidth().padding(start = 8.dp, end = 8.dp, top = 6.dp, bottom = 8.dp).heightIn(min = 48.dp)
            .background(colors.field, RoundedCornerShape(24.dp)).border(1.dp, colors.line, RoundedCornerShape(24.dp))
            .padding(start = 14.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BasicTextField(
            text,
            onText,
            Modifier.weight(1f).padding(vertical = 10.dp),
            textStyle = TextStyle(color = colors.text, fontSize = 16.sp, textDirection = TextDirection.Content),
            visualTransformation = BidiInput,
            cursorBrush = SolidColor(accent),
            maxLines = 3,
            decorationBox = { field ->
                if (text.isEmpty()) Text(stringResource(R.string.chat_message_hint), color = colors.muted, fontSize = 16.sp)
                field()
            },
        )
        val label = stringResource(R.string.question_send)
        Box(
            Modifier.size(40.dp).clip(CircleShape).background(accent.copy(alpha = if (canSend) 1f else 0.45f))
                .semantics { contentDescription = label }.clickable(enabled = canSend, role = Role.Button, onClick = send),
            contentAlignment = Alignment.Center,
        ) { SendMark(Color.White) }
    }
}

@Composable
private fun CallAction(
    label: String,
    color: Color,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Box(
        modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp))
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = 12.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = color, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
    }
}

@Composable
private fun CallPrimaryAction(
    label: String,
    modifier: Modifier,
    onClick: () -> Unit,
) {
    Box(
        modifier.heightIn(min = 46.dp).clip(RoundedCornerShape(12.dp))
            .background(accent).clickable(role = Role.Button, onClick = onClick).padding(horizontal = 12.dp, vertical = 8.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = Color.White, fontSize = 15.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
    }
}

@Composable
private fun CameraLabel(
    label: String,
    modifier: Modifier = Modifier,
) {
    Text(
        label,
        modifier.clip(RoundedCornerShape(7.dp)).background(cameraGlass).padding(horizontal = 6.dp, vertical = 2.dp),
        color = Color.White,
        fontSize = 12.sp,
        fontWeight = FontWeight.SemiBold,
    )
}

@Composable
private fun PreviewControl(
    icon: List<String>,
    label: String,
    off: Boolean,
    cameraOn: Boolean,
    onClick: () -> Unit,
) {
    Column(
        Modifier.widthIn(min = 82.dp).clickable(role = Role.Button, onClick = onClick),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Box(
            Modifier.size(48.dp).clip(CircleShape)
                .background(if (off) Color.White else cameraGlass)
                .border(1.dp, Color.White.copy(alpha = 0.28f), CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Glyph(if (off) icon + callSlash else icon, if (off) Color(0xFF141B24) else Color.White, 22.dp)
        }
        if (cameraOn) {
            CameraLabel(label)
        } else {
            Text(label, color = ink().text, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
        }
    }
}

@Composable
private fun CallControl(
    icon: List<String>,
    label: String,
    modifier: Modifier = Modifier,
    off: Boolean = false,
    selected: Boolean = false,
    danger: Boolean = false,
    onClick: () -> Unit,
) {
    val colors = ink()
    val highlighted = selected || off
    val fill =
        when {
            danger -> Color(0xFFBA353A)
            highlighted -> callTint()
            else -> colors.field
        }
    val glyphColor =
        when {
            danger -> Color.White
            highlighted -> accentText()
            else -> colors.text
        }
    Column(
        modifier.heightIn(min = 65.dp).clip(RoundedCornerShape(12.dp))
            .clickable(role = Role.Button, onClick = onClick).padding(horizontal = 2.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Box(
            Modifier.size(46.dp).clip(CircleShape).background(fill)
                .border(1.dp, if (danger || highlighted) Color.Transparent else colors.line, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            Glyph(if (off) icon + callSlash else icon, glyphColor, 22.dp)
        }
        Text(label, color = if (danger) colors.danger else colors.muted, fontSize = 11.sp, lineHeight = 14.sp, textAlign = TextAlign.Center)
    }
}
