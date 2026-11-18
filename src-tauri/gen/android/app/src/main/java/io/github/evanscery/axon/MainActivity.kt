package io.github.evanscery.axon

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onResume() {
    super.onResume()
    shown = this
  }

  override fun onPause() {
    if (shown === this) shown = null
    super.onPause()
  }

  companion object {
    @Volatile
    private var shown: MainActivity? = null

    /** Asks the user for a permission, when the window is in front. */
    fun ask(permission: String) {
      val activity = shown ?: return
      activity.runOnUiThread { activity.requestPermissions(arrayOf(permission), 2) }
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    // The assistant first: the window only looks at it.
    Axon.start(this)
    AxonService.start(this)
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // Android 13 and later ask the user once whether the app may notify.
    if (Build.VERSION.SDK_INT >= 33 &&
      checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
    ) {
      requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1)
    }
  }
}
