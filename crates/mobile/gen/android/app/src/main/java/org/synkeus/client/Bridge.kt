package org.synkeus.client

import android.Manifest
import android.annotation.SuppressLint
import android.app.DownloadManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.provider.Settings
import android.webkit.MimeTypeMap
import androidx.core.app.NotificationCompat
import androidx.core.content.FileProvider
import java.io.File
import java.nio.ByteBuffer

/**
 * Pont avec le cœur en Rust (`crates/system/src/android.rs`). Les fonctions
 * `@JvmStatic` sont appelées par lui, depuis ses propres fils ; les
 * `external` sont écrites en Rust (`crates/mobile/src/lib.rs`).
 */
@SuppressLint("StaticFieldLeak") // Contexte de l'application, et activité visible seulement.
object Bridge {
  private const val NOTICE = 2
  private const val NOTICE_CHANNEL = "demandes"

  lateinit var context: Context
    private set

  /** L'activité, quand elle est à l'écran. */
  @Volatile var activity: MainActivity? = null

  val main = Handler(Looper.getMainLooper())

  @JvmStatic private external fun init(downloads: String, device: String)

  @JvmStatic external fun pushFrame(
    pixels: ByteBuffer, width: Int, height: Int, stride: Int, screenWidth: Int, screenHeight: Int,
  )

  @JvmStatic external fun sharingStopped()

  @JvmStatic external fun filesPicked(paths: Array<String>)

  fun start(app: Context) {
    if (::context.isInitialized) return
    context = app
    System.loadLibrary("synkeus_mobile_lib")
    val name = Settings.Global.getString(app.contentResolver, Settings.Global.DEVICE_NAME)
    val downloads = File(app.cacheDir, "recus")
    // Transferts passés : copies des fichiers envoyés, réceptions interrompues.
    File(app.cacheDir, "envois").deleteRecursively()
    downloads.deleteRecursively()
    init(downloads.path, name ?: "${Build.MANUFACTURER} ${Build.MODEL}")
  }

  private fun open(intent: Intent) = context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))

  // ---------------------------------------------------------------- écran

  @JvmStatic fun sharing(): Boolean = CaptureService.running

  @JvmStatic fun shareScreen(keep: Boolean) {
    if (keep) CaptureService.keep = true
    if (!CaptureService.running) main.post { open(Intent(context, ShareActivity::class.java)) }
  }

  @JvmStatic fun sessionOver() {
    if (!CaptureService.keep) context.stopService(Intent(context, CaptureService::class.java))
  }

  @JvmStatic fun immersive(on: Boolean) {
    main.post { activity?.immersive(on) }
  }

  // ---------------------------------------------------------------- gestes et clavier

  @JvmStatic fun controlEnabled(): Boolean = ControlService.instance != null

  @JvmStatic fun openControlSettings() = open(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))

  private fun control(action: ControlService.() -> Unit) {
    main.post { ControlService.instance?.action() }
  }

  @JvmStatic fun touch(step: Int, x: Int, y: Int) = control { touch(step, x.toFloat(), y.toFloat()) }

  @JvmStatic fun scroll(x: Int, y: Int, dx: Int, dy: Int) = control { scroll(x.toFloat(), y.toFloat(), dx, dy) }

  @JvmStatic fun systemButton(action: Int) = control { performGlobalAction(action) }

  @JvmStatic fun writeText(text: String) = control { writeText(text) }

  @JvmStatic fun pressKey(code: Int, meta: Int) = control { pressKey(code, meta) }

  // ---------------------------------------------------------------- presse-papier

  private val clips get() = context.getSystemService(ClipboardManager::class.java)
  private var clipTime = 0L
  private var clipText: String? = null

  /**
   * Android ne le laisse lire qu'à l'application qui a le focus, et prévient la
   * personne : le contenu n'est lu que s'il a changé (sa date est libre).
   */
  @JvmStatic @Synchronized fun clipboard(): String? {
    if (activity?.hasWindowFocus() != true) return clipText
    val time = clips.primaryClipDescription?.timestamp ?: return clipText
    if (time != clipTime) {
      clipTime = time
      clipText = clips.primaryClip?.takeIf { it.itemCount > 0 }?.getItemAt(0)?.text?.toString()
    }
    return clipText
  }

  @JvmStatic @Synchronized fun setClipboard(text: String) {
    clips.setPrimaryClip(ClipData.newPlainText("SynKeus", text))
    clipText = text
  }

  // ---------------------------------------------------------------- fichiers

  @JvmStatic fun pickFiles() {
    main.post { open(Intent(context, PickActivity::class.java)) }
  }

  /** Déplace un fichier reçu dans « Téléchargements/SynKeus ». */
  @JvmStatic fun publishFile(path: String) {
    val file = File(path)
    val type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase())
    val values = ContentValues().apply {
      put(MediaStore.Downloads.DISPLAY_NAME, file.name)
      put(MediaStore.Downloads.MIME_TYPE, type ?: "application/octet-stream")
      put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/SynKeus")
      put(MediaStore.Downloads.IS_PENDING, 1)
    }
    val resolver = context.contentResolver
    val uri = checkNotNull(resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values))
    checkNotNull(resolver.openOutputStream(uri)).use { out -> file.inputStream().use { it.copyTo(out) } }
    values.clear()
    values.put(MediaStore.Downloads.IS_PENDING, 0)
    resolver.update(uri, values, null, null)
    file.delete()
  }

  @JvmStatic fun openDownloads() = open(Intent(DownloadManager.ACTION_VIEW_DOWNLOADS))

  // ---------------------------------------------------------------- mise à jour

  /** L'installateur d'Android demande confirmation, puis propose de rouvrir SynKeus. */
  @JvmStatic fun installPackage(path: String) {
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.maj", File(path))
    open(
      Intent(Intent.ACTION_VIEW)
        .setDataAndType(uri, "application/vnd.android.package-archive")
        .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),
    )
  }

  // ---------------------------------------------------------------- notifications

  val notifications get() = context.getSystemService(NotificationManager::class.java)

  fun openApp(): PendingIntent = PendingIntent.getActivity(
    context, 0, Intent(context, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
  )

  fun mayNotify(): Boolean = Build.VERSION.SDK_INT < 33 ||
    context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

  /** Demande ou message reçu pendant que SynKeus est caché. */
  @JvmStatic fun notify(text: String) {
    if (activity != null) return
    notifications.createNotificationChannel(
      NotificationChannel(NOTICE_CHANNEL, "Demandes et messages", NotificationManager.IMPORTANCE_HIGH),
    )
    val notice = NotificationCompat.Builder(context, NOTICE_CHANNEL)
      .setSmallIcon(R.drawable.ic_notice)
      .setContentTitle("SynKeus")
      .setContentText(text)
      .setPriority(NotificationCompat.PRIORITY_HIGH)
      .setContentIntent(openApp())
      .setAutoCancel(true)
      .build()
    notifications.notify(NOTICE, notice)
  }

  fun cancelNotice() = notifications.cancel(NOTICE)
}
