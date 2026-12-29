package org.synkeus.client

import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.graphics.PixelFormat
import android.graphics.Point
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.ImageReader
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.view.Display
import androidx.core.app.NotificationCompat

/** Capture l'écran tant que la personne l'autorise, et donne chaque image au cœur. */
class CaptureService : Service() {
  private lateinit var thread: HandlerThread
  private lateinit var worker: Handler
  private lateinit var displays: DisplayManager
  private var projection: MediaProjection? = null
  private var output: VirtualDisplay? = null
  private var reader: ImageReader? = null
  private var screen = Point()

  private val rotation = object : DisplayManager.DisplayListener {
    override fun onDisplayAdded(id: Int) {}
    override fun onDisplayRemoved(id: Int) {}
    override fun onDisplayChanged(id: Int) {
      if (id == Display.DEFAULT_DISPLAY && output != null && screenSize() != screen) resize()
    }
  }

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onCreate() {
    super.onCreate()
    displays = getSystemService(DisplayManager::class.java)
    thread = HandlerThread("synkeus-ecran").apply { start() }
    worker = Handler(thread.looper)
  }

  override fun onStartCommand(intent: Intent?, flags: Int, id: Int): Int {
    if (intent?.action == STOP) {
      keep = false
      stopSelf()
      return START_NOT_STICKY
    }
    @Suppress("DEPRECATION")
    val consent = intent?.getParcelableExtra<Intent>(CONSENT)
    if (consent == null || projection != null) return START_NOT_STICKY
    // Dans cet ordre : Android refuse la capture hors d'un service visible.
    startForeground(NOTICE, notice(), ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
    val manager = getSystemService(MediaProjectionManager::class.java)
    val projection = manager.getMediaProjection(Activity.RESULT_OK, consent) ?: return START_NOT_STICKY
    this.projection = projection
    projection.registerCallback(object : MediaProjection.Callback() {
      // Arrêté par la personne, ou par le verrouillage du téléphone.
      override fun onStop() = stopSelf()
    }, Bridge.main)
    val images = newReader()
    output = projection.createVirtualDisplay(
      "SynKeus", images.width, images.height, resources.displayMetrics.densityDpi,
      DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, images.surface, null, null,
    )
    displays.registerDisplayListener(rotation, Bridge.main)
    running = true
    return START_NOT_STICKY
  }

  @Suppress("DEPRECATION")
  private fun screenSize() = Point().also { displays.getDisplay(Display.DEFAULT_DISPLAY).getRealSize(it) }

  /** Les images sont réduites par le système : elles se copient et s'encodent plus vite. */
  private fun newReader(): ImageReader {
    val size = screenSize()
    screen = size
    val scale = minOf(1f, MAX_SIDE / maxOf(size.x, size.y))
    val side = { v: Int -> maxOf(2, (v * scale).toInt() and 1.inv()) }
    return ImageReader.newInstance(side(size.x), side(size.y), PixelFormat.RGBA_8888, 3).also { images ->
      reader = images
      images.setOnImageAvailableListener({ from ->
        from.acquireLatestImage()?.use { image ->
          val plane = image.planes[0]
          Bridge.pushFrame(plane.buffer, image.width, image.height, plane.rowStride, size.x, size.y)
        }
      }, worker)
    }
  }

  private fun resize() {
    val old = reader
    val images = newReader()
    output?.resize(images.width, images.height, resources.displayMetrics.densityDpi)
    output?.surface = images.surface
    worker.post { old?.close() }
  }

  private fun notice() = NotificationCompat.Builder(this, CHANNEL).run {
    Bridge.notifications.createNotificationChannel(
      NotificationChannel(CHANNEL, "Partage de l'écran", NotificationManager.IMPORTANCE_LOW),
    )
    val stop = PendingIntent.getService(
      this@CaptureService, 0, Intent(this@CaptureService, CaptureService::class.java).setAction(STOP),
      PendingIntent.FLAG_IMMUTABLE,
    )
    setSmallIcon(R.drawable.ic_notice)
    setContentTitle("SynKeus partage l'écran")
    setContentIntent(Bridge.openApp())
    setOngoing(true)
    addAction(0, "Arrêter", stop)
    build()
  }

  override fun onDestroy() {
    running = false
    displays.unregisterDisplayListener(rotation)
    output?.release()
    projection?.stop()
    // Après la dernière image en cours de copie.
    worker.post {
      reader?.close()
      Bridge.sharingStopped()
      thread.quitSafely()
    }
    super.onDestroy()
  }

  companion object {
    const val CONSENT = "consent"
    private const val STOP = "stop"
    private const val CHANNEL = "partage"
    private const val NOTICE = 1

    /** Plus grand côté des images envoyées. */
    private const val MAX_SIDE = 1600f

    @Volatile var running = false
      private set

    /** Partage demandé dans les réglages : il ne s'arrête pas avec la session. */
    @Volatile var keep = false
  }
}
