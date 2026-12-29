package org.synkeus.client

import android.Manifest
import android.app.Activity
import android.content.Intent
import android.media.projection.MediaProjectionConfig
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Bundle

/** Fenêtre invisible : Android y demande à la personne si elle partage son écran. */
class ShareActivity : Activity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    if (savedInstanceState != null) return
    // Sans notification, la personne ne verrait pas que le partage continue.
    if (Bridge.mayNotify()) askScreen() else requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 0)
  }

  override fun onRequestPermissionsResult(code: Int, permissions: Array<out String>, results: IntArray) = askScreen()

  private fun askScreen() {
    val manager = getSystemService(MediaProjectionManager::class.java)
    // Sinon, Android 14 propose d'abord de ne partager qu'une application.
    val intent = if (Build.VERSION.SDK_INT >= 34) {
      manager.createScreenCaptureIntent(MediaProjectionConfig.createConfigForDefaultDisplay())
    } else {
      manager.createScreenCaptureIntent()
    }
    @Suppress("DEPRECATION")
    startActivityForResult(intent, 0)
  }

  @Deprecated("Deprecated in Java")
  override fun onActivityResult(request: Int, result: Int, data: Intent?) {
    if (result == RESULT_OK && data != null) {
      startForegroundService(Intent(this, CaptureService::class.java).putExtra(CaptureService.CONSENT, data))
    } else {
      CaptureService.keep = false
    }
    finish()
  }
}
