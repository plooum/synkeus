package org.synkeus.client

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.accessibilityservice.GestureDescription.StrokeDescription
import android.graphics.Path
import android.graphics.PointF
import android.os.Build
import android.os.Bundle
import android.os.SystemClock
import android.view.KeyEvent
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/**
 * Fait les gestes et écrit le texte de la personne qui contrôle. Android ne le
 * permet qu'à un service d'accessibilité, activé à la main dans ses réglages.
 * Toutes les fonctions s'appellent depuis le fil principal.
 */
class ControlService : AccessibilityService() {
  private class Step(val kind: Int, val x: Float, val y: Float)

  private val steps = ArrayDeque<Step>()
  private var stroke: StrokeDescription? = null
  private var last = PointF()
  private var busy = false
  private var sentAt = 0L

  override fun onServiceConnected() {
    instance = this
  }

  override fun onAccessibilityEvent(event: AccessibilityEvent?) {}

  override fun onInterrupt() {}

  override fun onDestroy() {
    if (instance === this) instance = null
    super.onDestroy()
  }

  // ---------------------------------------------------------------- doigt

  /** Doigt posé, déplacé ou levé, à la suite de ce qui est en cours. */
  fun touch(kind: Int, x: Float, y: Float) {
    steps.addLast(Step(kind, maxOf(0f, x), maxOf(0f, y)))
    advance()
  }

  // Android n'accepte qu'un geste à la fois : le doigt avance par morceaux, chacun
  // prolongeant le précédent. Ce qui arrive entre-temps attend, puis part d'un coup.
  private fun advance() {
    if (busy) return
    val first = steps.removeFirstOrNull() ?: return
    val previous = stroke
    if (first.kind == DOWN) {
      last = PointF(first.x, first.y)
      send(StrokeDescription(Path().apply { moveTo(first.x, first.y) }, 0, 1, true))
      return
    }
    // Suite d'un geste interrompu.
    if (previous == null) return advance()
    val path = Path().apply { moveTo(last.x, last.y) }
    var step = first
    while (true) {
      if (step.x != last.x || step.y != last.y) path.lineTo(step.x, step.y)
      last = PointF(step.x, step.y)
      if (step.kind == UP || steps.firstOrNull().let { it == null || it.kind == DOWN }) break
      step = steps.removeFirst()
    }
    // Durée réelle du mouvement, sans prendre de retard.
    val duration = (SystemClock.uptimeMillis() - sentAt).coerceIn(1, 40)
    send(previous.continueStroke(path, 0, duration, step.kind != UP))
  }

  private fun send(next: StrokeDescription) {
    stroke = next.takeIf { it.willContinue() }
    sentAt = SystemClock.uptimeMillis()
    busy = dispatchGesture(GestureDescription.Builder().addStroke(next).build(), object : GestureResultCallback() {
      override fun onCompleted(gesture: GestureDescription?) = done(true)
      override fun onCancelled(gesture: GestureDescription?) = done(false)
    }, null)
    if (!busy) stroke = null
  }

  private fun done(completed: Boolean) {
    busy = false
    // Quelqu'un a touché l'écran : le geste est perdu jusqu'au prochain appui.
    if (!completed) stroke = null
    advance()
  }

  /** Molette : un petit glissement sous le pointeur, dans l'autre sens. */
  fun scroll(x: Float, y: Float, dx: Int, dy: Int) {
    if (busy || stroke != null) return
    val screen = resources.displayMetrics
    val notch = screen.heightPixels * 0.08f
    val toX = (x - dx * notch).coerceIn(1f, screen.widthPixels - 1f)
    val toY = (y - dy * notch).coerceIn(1f, screen.heightPixels - 1f)
    val path = Path().apply {
      moveTo(x, y)
      lineTo(toX, toY)
    }
    send(StrokeDescription(path, 0, 80))
  }

  // ---------------------------------------------------------------- clavier

  private val typing get() = if (Build.VERSION.SDK_INT >= 33) inputMethod?.currentInputConnection else null

  fun writeText(text: String) {
    val connection = typing
    if (connection != null && Build.VERSION.SDK_INT >= 33) connection.commitText(text, 1, null)
    else edit { before, after -> Pair(before + text, after) }
  }

  fun pressKey(code: Int, meta: Int) {
    val connection = typing
    if (connection != null && Build.VERSION.SDK_INT >= 33) {
      val now = SystemClock.uptimeMillis()
      for (action in intArrayOf(KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP)) {
        connection.sendKeyEvent(KeyEvent(now, now, action, code, 0, meta))
      }
      return
    }
    when (code) {
      KeyEvent.KEYCODE_DEL -> edit { before, after -> Pair(before.dropLast(1), after) }
      KeyEvent.KEYCODE_FORWARD_DEL -> edit { before, after -> Pair(before, after.drop(1)) }
      KeyEvent.KEYCODE_ENTER -> if (Build.VERSION.SDK_INT >= 30) {
        findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
          ?.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id)
      }
    }
  }

  /** Avant Android 13 : remplace le texte du champ, de part et d'autre du curseur. */
  private fun edit(change: (String, String) -> Pair<String, String>) {
    val field = findFocus(AccessibilityNodeInfo.FOCUS_INPUT) ?: return
    val text = if (field.isShowingHintText) "" else field.text?.toString().orEmpty()
    val start = field.textSelectionStart.takeIf { it in 0..text.length } ?: text.length
    val end = field.textSelectionEnd.takeIf { it in start..text.length } ?: start
    val (before, after) = change(text.take(start), text.drop(end))
    field.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply {
      putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, before + after)
    })
    field.performAction(AccessibilityNodeInfo.ACTION_SET_SELECTION, Bundle().apply {
      putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_START_INT, before.length)
      putInt(AccessibilityNodeInfo.ACTION_ARGUMENT_SELECTION_END_INT, before.length)
    })
  }

  companion object {
    private const val DOWN = 0
    private const val UP = 2

    /** Présent quand la personne a activé le service. */
    @Volatile var instance: ControlService? = null
      private set
  }
}
