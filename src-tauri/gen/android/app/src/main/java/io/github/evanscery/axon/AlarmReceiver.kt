package io.github.evanscery.axon

import android.app.AlarmManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/**
 * The alarm of the next scheduled task rang: the phone is held awake and the assistant
 * looks at its tasks now (see Axon.wakeAt). Also, when the user allows alarms on the
 * minute, the alarm already set is set again as an exact one.
 */
class AlarmReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    when (intent.action) {
      AlarmManager.ACTION_SCHEDULE_EXACT_ALARM_PERMISSION_STATE_CHANGED -> {
        AxonService.start(context)
        Axon.start(context)
        Axon.rearm()
      }
      else -> {
        // Held before anything else: the phone may fall asleep again while the
        // assistant opens.
        Axon.hold(context)
        // An exact alarm lets the app start its service from the background.
        AxonService.start(context)
        Axon.start(context)
        Axon.awake()
      }
    }
  }
}
