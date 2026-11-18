package io.github.evanscery.axon

import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.util.Log

/**
 * Keeps the process, and with it the assistant, when no window is open: the mail
 * connection stays up and scheduled tasks run. There is no server that could do this
 * for the phone.
 */
class AxonService : Service() {
  override fun onCreate() {
    super.onCreate()
    Axon.start(this)
    if (Build.VERSION.SDK_INT >= 34) {
      startForeground(ID, Axon.status(), ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
    } else {
      startForeground(ID, Axon.status())
    }
    live = this
  }

  // If the system kills the process, it starts the service again, and the assistant with it.
  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int = START_STICKY

  override fun onDestroy() {
    live = null
    super.onDestroy()
  }

  override fun onBind(intent: Intent?): IBinder? = null

  companion object {
    private const val ID = 1

    @Volatile
    private var live: AxonService? = null

    fun start(context: Context) {
      try {
        context.startForegroundService(Intent(context, AxonService::class.java))
      } catch (e: Exception) {
        // Android refuses when the app is in the background; the next time the window opens, it works.
        Log.w("Axon", "the background service did not start", e)
      }
    }

    /**
     * What the service is doing besides its usual work: a call the user hears (shown to
     * Android as the app's own), with the microphone once they took it over. Android lets
     * the app keep the microphone in the background only when the service says so.
     */
    fun calling(phone: Boolean, microphone: Boolean) {
      val service = live ?: return
      if (Build.VERSION.SDK_INT < 30) return
      var types = if (Build.VERSION.SDK_INT >= 34) ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE else 0
      if (microphone) types = types or ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
      if (phone) types = types or ServiceInfo.FOREGROUND_SERVICE_TYPE_PHONE_CALL
      try {
        if (types == 0) service.startForeground(ID, Axon.status()) else service.startForeground(ID, Axon.status(), types)
      } catch (e: Exception) {
        Log.w("Axon", "the service did not take on the call", e)
      }
    }

    /** Shows the permanent notification again, after its text changed. */
    fun refresh() {
      val service = live ?: return
      val manager = service.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
      manager.notify(ID, Axon.status())
    }
  }
}
