package io.github.evanscery.axon

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent

/** After a reboot or an update of the app, the assistant goes back to work without being opened. */
class BootReceiver : BroadcastReceiver() {
  override fun onReceive(context: Context, intent: Intent) {
    when (intent.action) {
      Intent.ACTION_BOOT_COMPLETED, Intent.ACTION_MY_PACKAGE_REPLACED -> AxonService.start(context)
    }
  }
}
