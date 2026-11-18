package io.github.evanscery.axon

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.AudioEffect
import android.media.audiofx.NoiseSuppressor
import android.net.Uri
import android.telecom.DisconnectCause
import android.util.Log
import androidx.core.telecom.CallAttributesCompat
import androidx.core.telecom.CallControlScope
import androidx.core.telecom.CallsManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/**
 * The phone's speaker and microphone for a call the user listens in on, and takes over.
 * The call itself runs in the assistant (over the user's SIP account); here it is only
 * heard and spoken into, in voice-call mode: the echo of the speaker is taken out of the
 * microphone, and the sound goes where a call's goes (earpiece, headset, Bluetooth).
 *
 * While the user listens, Android knows the call as the app's own (core-telecom): it
 * routes the sound, shows the call on its call screen and to a Bluetooth headset, and
 * ending it there stops the listening (which ends a call the user took over).
 *
 * Called by the assistant through Axon, from threads of its own that block here: the
 * speaker's write and the microphone's read keep the time.
 */
object CallAudio {
  private const val TAG = "Axon"
  private const val RATE = 16000
  private const val NO_PERMISSION = -2

  private val voice: AudioAttributes = AudioAttributes.Builder()
    .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
    .build()

  private var track: AudioTrack? = null
  private var record: AudioRecord? = null
  private var effects: List<AudioEffect> = emptyList()

  /** The call was ended on the system's side. */
  @Volatile
  private var ended = false

  private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
  private var calls: CallsManager? = null
  private var call: Job? = null

  @Volatile
  private var control: CallControlScope? = null

  private fun audio(context: Context): AudioManager = context.getSystemService(AudioManager::class.java)

  @Synchronized
  fun speakerOn(context: Context, title: String, number: String, incoming: Boolean): Int = try {
    stopSpeaker()
    ended = false
    announce(context, title, number, incoming)
    audio(context).mode = AudioManager.MODE_IN_COMMUNICATION
    val format = AudioFormat.Builder()
      .setSampleRate(RATE)
      .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
      .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
      .build()
    val least = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_MONO, AudioFormat.ENCODING_PCM_16BIT)
    track = AudioTrack.Builder()
      .setAudioAttributes(voice)
      .setAudioFormat(format)
      .setBufferSizeInBytes(maxOf(least, RATE / 10 * 2))
      .setTransferMode(AudioTrack.MODE_STREAM)
      .build()
      .also { it.play() }
    RATE
  } catch (e: Exception) {
    Log.w(TAG, "the speaker did not open", e)
    speakerOff(context)
    -1
  }

  /** Blocks until the speaker took the samples; -1 once the call ended on the system's side. */
  fun play(samples: ShortArray, count: Int): Int {
    if (ended) return -1
    val speaker = track ?: return -1
    return speaker.write(samples, 0, count)
  }

  private fun stopSpeaker() {
    track?.let {
      try {
        it.stop()
      } catch (e: Exception) {
        // Never started.
      }
      it.release()
    }
    track = null
  }

  @Synchronized
  fun speakerOff(context: Context) {
    stopSpeaker()
    if (record == null) audio(context).mode = AudioManager.MODE_NORMAL
    hangUpSystemCall()
    AxonService.calling(phone = false, microphone = record != null)
  }

  @SuppressLint("MissingPermission")
  @Synchronized
  fun micOn(context: Context): Int {
    if (context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
      MainActivity.ask(Manifest.permission.RECORD_AUDIO)
      return NO_PERMISSION
    }
    return try {
      stopMic()
      val format = AudioFormat.Builder()
        .setSampleRate(RATE)
        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
        .setChannelMask(AudioFormat.CHANNEL_IN_MONO)
        .build()
      val least = AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
      val mic = AudioRecord.Builder()
        .setAudioSource(MediaRecorder.AudioSource.VOICE_COMMUNICATION)
        .setAudioFormat(format)
        .setBufferSizeInBytes(maxOf(least, RATE / 5 * 2))
        .build()
      // Voice-call mode usually brings these; asked for in case it does not.
      effects = listOfNotNull(
        if (AcousticEchoCanceler.isAvailable()) AcousticEchoCanceler.create(mic.audioSessionId) else null,
        if (NoiseSuppressor.isAvailable()) NoiseSuppressor.create(mic.audioSessionId) else null,
      )
      effects.forEach { it.enabled = true }
      audio(context).mode = AudioManager.MODE_IN_COMMUNICATION
      mic.startRecording()
      record = mic
      AxonService.calling(phone = control != null, microphone = true)
      RATE
    } catch (e: Exception) {
      Log.w(TAG, "the microphone did not open", e)
      micOff(context)
      -1
    }
  }

  /** Blocks until `samples` is filled from the microphone; how many, or -1 when it stopped. */
  fun record(samples: ShortArray): Int {
    val mic = record ?: return -1
    return mic.read(samples, 0, samples.size)
  }

  private fun stopMic() {
    effects.forEach { it.release() }
    effects = emptyList()
    record?.let {
      try {
        it.stop()
      } catch (e: Exception) {
        // Never started.
      }
      it.release()
    }
    record = null
  }

  @Synchronized
  fun micOff(context: Context) {
    stopMic()
    if (track == null) audio(context).mode = AudioManager.MODE_NORMAL
    AxonService.calling(phone = control != null, microphone = false)
  }

  /** Tells Android about the call; without it the sound still plays. */
  private fun announce(context: Context, title: String, number: String, incoming: Boolean) {
    try {
      val manager = calls ?: CallsManager(context).also {
        it.registerAppWithTelecom(CallsManager.CAPABILITY_BASELINE)
        calls = it
      }
      val attributes = CallAttributesCompat(
        title,
        Uri.fromParts("tel", number, null),
        if (incoming) CallAttributesCompat.DIRECTION_INCOMING else CallAttributesCompat.DIRECTION_OUTGOING,
      )
      call = scope.launch {
        try {
          manager.addCall(
            attributes,
            onAnswer = {},
            onDisconnect = { ended = true },
            onSetActive = {},
            onSetInactive = {},
          ) {
            control = this
            launch { setActive() }
          }
        } catch (e: Exception) {
          Log.w(TAG, "the call is not shown to Android", e)
        }
      }
      AxonService.calling(phone = true, microphone = record != null)
    } catch (e: Exception) {
      Log.w(TAG, "the call is not shown to Android", e)
    }
  }

  private fun hangUpSystemCall() {
    val shown = control
    val job = call
    control = null
    call = null
    if (job == null) return
    scope.launch {
      try {
        shown?.disconnect(DisconnectCause(DisconnectCause.LOCAL))
      } catch (e: Exception) {
        Log.w(TAG, "the call did not end on Android's side", e)
      }
      job.cancel()
    }
  }
}
