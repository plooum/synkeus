package org.synkeus.client

import android.graphics.Color
import android.os.Bundle
import android.view.View
import android.view.WindowManager
import androidx.activity.SystemBarStyle
import androidx.activity.addCallback
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // Avant Tauri : le cœur, lancé par lui, se sert du pont.
    Bridge.start(applicationContext)
    // L'interface est toujours sombre.
    val dark = SystemBarStyle.dark(Color.TRANSPARENT)
    enableEdgeToEdge(dark, dark)
    super.onCreate(savedInstanceState)
    // Retour cache SynKeus sans couper la connexion ni la session.
    onBackPressedDispatcher.addCallback(this) { moveTaskToBack(true) }
    // La page s'arrête aux barres du système et au clavier.
    val content = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val types = WindowInsetsCompat.Type.systemBars() or
        WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
      val edges = insets.getInsets(types)
      view.setPadding(edges.left, edges.top, edges.right, edges.bottom)
      WindowInsetsCompat.CONSUMED
    }
  }

  override fun onStart() {
    super.onStart()
    Bridge.activity = this
    Bridge.cancelNotice()
  }

  override fun onStop() {
    super.onStop()
    if (Bridge.activity === this) Bridge.activity = null
  }

  /** Pendant un contrôle : écran allumé, sans les barres du système. */
  fun immersive(on: Boolean) {
    val bars = WindowInsetsControllerCompat(window, window.decorView)
    bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
    if (on) {
      window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
      bars.hide(WindowInsetsCompat.Type.systemBars())
    } else {
      window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
      bars.show(WindowInsetsCompat.Type.systemBars())
    }
  }
}
