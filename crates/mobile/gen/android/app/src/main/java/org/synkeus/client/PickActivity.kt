package org.synkeus.client

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.OpenableColumns
import java.io.File
import kotlin.concurrent.thread

/** Fenêtre invisible : sélecteur de fichiers d'Android, puis copie des fichiers choisis. */
class PickActivity : Activity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    if (savedInstanceState != null) return
    val intent = Intent(Intent.ACTION_OPEN_DOCUMENT)
      .addCategory(Intent.CATEGORY_OPENABLE)
      .setType("*/*")
      .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true)
    @Suppress("DEPRECATION")
    startActivityForResult(intent, 0)
  }

  @Deprecated("Deprecated in Java")
  override fun onActivityResult(request: Int, result: Int, data: Intent?) {
    val clip = data?.clipData
    val files = when {
      result != RESULT_OK -> emptyList()
      clip != null -> List(clip.itemCount) { clip.getItemAt(it).uri }
      else -> listOfNotNull(data?.data)
    }
    // L'activité peut disparaître avant la fin de la copie.
    thread { Bridge.filesPicked(files.mapNotNull(::copy).toTypedArray()) }
    finish()
  }

  /** Le cœur lit des fichiers, pas les adresses d'Android : il lui faut une copie. */
  private fun copy(uri: Uri): String? = runCatching {
    val resolver = Bridge.context.contentResolver
    val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
      if (it.moveToFirst()) it.getString(0) else null
    }
    val dir = File(Bridge.context.cacheDir, "envois/${System.nanoTime()}").apply { mkdirs() }
    val file = File(dir, File(name ?: "fichier").name)
    checkNotNull(resolver.openInputStream(uri)).use { input -> file.outputStream().use { input.copyTo(it) } }
    file.path
  }.getOrNull()
}
