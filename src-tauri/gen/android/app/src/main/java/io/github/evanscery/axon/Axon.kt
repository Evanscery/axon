package io.github.evanscery.axon

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PowerManager
import android.provider.Settings
import androidx.annotation.Keep
import java.util.Locale
import java.util.concurrent.atomic.AtomicInteger

/**
 * The assistant in this process. It is opened once, by whichever comes first: the
 * activity, or the service when Android starts the app without a window (after a
 * reboot, or to bring the service back). The assistant itself is the Rust library; this
 * object is its way to the system: notifications, and the battery setting.
 *
 * The functions marked "called by the assistant" are called from Rust by name.
 */
@Keep
object Axon {
  const val STATUS = "status"
  private const val URGENT = "urgent"
  private const val BRIEFS = "briefs"
  private const val DIGEST = "digest"

  private lateinit var app: Context
  private var started = false
  private val next = AtomicInteger(100)

  /** The line under the app's name in the permanent notification. */
  @Volatile
  var running = ""
    private set

  @Synchronized
  fun start(context: Context) {
    if (started) return
    started = true
    app = context.applicationContext
    // Until the assistant gives the channels their names in the user's language.
    channels("Axon", "Axon", "Axon", "Axon")
    System.loadLibrary("axon_app_lib")
    open(app, app.applicationInfo.dataDir, Locale.getDefault().toLanguageTag())
  }

  private external fun open(context: Context, dir: String, locale: String)

  /** Tells the assistant that the alarm of a scheduled task woke the phone. */
  private external fun woke()

  /** The time of the alarm last asked for, -1 for none. */
  @Volatile
  private var nextAt = -1L
  private var lock: PowerManager.WakeLock? = null

  private fun alarm(context: Context): PendingIntent =
    PendingIntent.getBroadcast(
      context, 0, Intent(context, AlarmReceiver::class.java),
      PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
    )

  /** Called by the assistant: the next scheduled task is due at `at` (ms since the epoch); -1: none. */
  @Keep
  fun wakeAt(at: Long) {
    nextAt = at
    val alarms = app.getSystemService(AlarmManager::class.java)
    if (at < 0) {
      alarms.cancel(alarm(app))
    } else if (exactAlarms()) {
      alarms.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, alarm(app))
    } else {
      // Without the user's permission Android rings a while later, within minutes.
      alarms.setAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, at, alarm(app))
    }
  }

  /** The alarm again, after the permission changed. */
  fun rearm() {
    if (nextAt >= 0) wakeAt(nextAt)
  }

  /** Keeps the phone awake for the scheduled work, at most ten minutes. */
  @Synchronized
  fun hold(context: Context) {
    val power = context.applicationContext.getSystemService(Context.POWER_SERVICE) as PowerManager
    val held = lock ?: power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "axon:scheduled").also {
      it.setReferenceCounted(false)
      lock = it
    }
    held.acquire(10 * 60 * 1000L)
  }

  /** The alarm rang and the assistant is open. */
  fun awake() {
    if (started) woke() else release()
  }

  /** Called by the assistant: the work the alarm woke the phone for is done. */
  @Keep
  @Synchronized
  fun release() {
    lock?.let { if (it.isHeld) it.release() }
  }

  /** Called by the assistant: whether alarms ring on the minute (Android 12 on asks the user). */
  @Keep
  fun exactAlarms(): Boolean =
    Build.VERSION.SDK_INT < 31 || app.getSystemService(AlarmManager::class.java).canScheduleExactAlarms()

  /** Called by the assistant: opens the system's page that allows alarms on the minute. */
  @Keep
  fun askExactAlarms() {
    if (Build.VERSION.SDK_INT < 31) return
    val intent = Intent(Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM, Uri.parse("package:${app.packageName}"))
      .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    try {
      app.startActivity(intent)
    } catch (e: Exception) {
      app.startActivity(
        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${app.packageName}"))
          .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
      )
    }
  }

  private fun manager() = app.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager

  private fun channels(status: String, urgent: String, briefs: String, digest: String) {
    val list = listOf(
      NotificationChannel(STATUS, status, NotificationManager.IMPORTANCE_LOW).apply { setShowBadge(false) },
      NotificationChannel(URGENT, urgent, NotificationManager.IMPORTANCE_HIGH),
      NotificationChannel(BRIEFS, briefs, NotificationManager.IMPORTANCE_DEFAULT),
      NotificationChannel(DIGEST, digest, NotificationManager.IMPORTANCE_LOW),
    )
    manager().createNotificationChannels(list)
  }

  private fun window(): PendingIntent {
    val intent = Intent(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
    return PendingIntent.getActivity(app, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
  }

  /** The permanent notification of the foreground service. */
  fun status(): Notification =
    Notification.Builder(app, STATUS)
      .setSmallIcon(R.drawable.ic_stat_axon)
      .setContentTitle(app.getString(R.string.app_name))
      .setContentText(running)
      .setContentIntent(window())
      .setOngoing(true)
      .build()

  /** Called by the assistant once it is open: the texts in the user's language. */
  @Keep
  fun ready(running: String, status: String, urgent: String, briefs: String, digest: String) {
    this.running = running
    channels(status, urgent, briefs, digest)
    AxonService.refresh()
  }

  /** Called by the assistant: something it wrote for the user. level: 2 urgent, 1 normal, 0 digest. */
  @Keep
  fun show(title: String, body: String, level: Int) {
    val channel = when (level) {
      2 -> URGENT
      0 -> DIGEST
      else -> BRIEFS
    }
    val notification = Notification.Builder(app, channel)
      .setSmallIcon(R.drawable.ic_stat_axon)
      .setContentTitle(title)
      .setContentText(body)
      .setStyle(Notification.BigTextStyle().bigText(body))
      .setContentIntent(window())
      .setAutoCancel(true)
      .build()
    manager().notify(next.incrementAndGet(), notification)
  }

  /** Called by the assistant: plays a call to the user; the speaker's rate, or -1. incoming: 1 or 0. */
  @Keep
  fun speakerOn(title: String, number: String, incoming: Int): Int = CallAudio.speakerOn(app, title, number, incoming == 1)

  /** Called by the assistant: sound for the speaker; blocks until it is taken. -1: the call ended on the system's side. */
  @Keep
  fun play(samples: ShortArray, count: Int): Int = CallAudio.play(samples, count)

  @Keep
  fun speakerOff() = CallAudio.speakerOff(app)

  /** Called by the assistant: the microphone's rate; -2 without the user's permission (they are asked), -1. */
  @Keep
  fun micOn(): Int = CallAudio.micOn(app)

  /** Called by the assistant: fills `samples` from the microphone; how many, or -1. */
  @Keep
  fun record(samples: ShortArray): Int = CallAudio.record(samples)

  @Keep
  fun micOff() = CallAudio.micOff(app)

  /** Called by the assistant: whether the system lets the app work while the phone sleeps. */
  @Keep
  fun unrestricted(): Boolean {
    val power = app.getSystemService(Context.POWER_SERVICE) as PowerManager
    return power.isIgnoringBatteryOptimizations(app.packageName)
  }

  /** Called by the assistant: opens the system's question about the battery restriction. */
  @Keep
  fun askUnrestricted() {
    val intent = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${app.packageName}"))
      .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
    try {
      app.startActivity(intent)
    } catch (e: Exception) {
      // Some systems have no such screen; the app's battery page does the same by hand.
      app.startActivity(
        Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:${app.packageName}"))
          .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
      )
    }
  }
}
