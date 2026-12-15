package dev.belegbar.app

import android.app.Activity
import android.content.ContentResolver
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.graphics.pdf.PdfRenderer
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.provider.OpenableColumns
import android.util.Base64
import android.util.Log
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.result.ActivityResult
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts.PickMultipleVisualMedia
import androidx.activity.result.contract.ActivityResultContracts.PickVisualMedia
import androidx.core.content.FileProvider
import androidx.core.content.IntentCompat
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.android.gms.common.api.OptionalModuleApi
import com.google.android.gms.common.moduleinstall.InstallStatusListener
import com.google.android.gms.common.moduleinstall.ModuleInstall
import com.google.android.gms.common.moduleinstall.ModuleInstallRequest
import com.google.android.gms.common.moduleinstall.ModuleInstallStatusUpdate.InstallState
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.common.MlKit
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.documentscanner.GmsDocumentScannerOptions
import com.google.mlkit.vision.documentscanner.GmsDocumentScanning
import com.google.mlkit.vision.documentscanner.GmsDocumentScanningResult
import com.google.mlkit.vision.text.Text
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import org.json.JSONArray
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.util.UUID
import java.util.concurrent.Executors

/** Sprache dieses Geräts laut Einstellungen der App: „de“ oder „en“; jeder Aufruf von Rust gibt sie mit. */
@InvokeArg
class SprachArgs {
  var sprache: String = "de"
}

/** Fehler mit Meldung in beiden Sprachen; welche gilt, steht erst beim Melden fest. */
class NativFehler(val de: String, val en: String) : IOException(de)

@InvokeArg
class PfadArgs {
  lateinit var pfad: String
}

@InvokeArg
class MlKitArgs {
  /** Zustimmung des Nutzers zu ML Kit (Scanner und Texterkennung) */
  var mlkit: Boolean = false
}

@InvokeArg
class SichtschutzArgs {
  var an: Boolean = false
}

/**
 * Native Funktionen von Belegbar, aufgerufen vom eingebetteten Server (Rust, `crates/app/src/nativ.rs`),
 * nicht aus dem WebView: Belege scannen, Bilder wählen, Geteiltes annehmen, Text erkennen (ML Kit, auf
 * dem Gerät) und PDF-Seiten als Bild. Dateien gehen als Pfad im App-Verzeichnis an Rust; Rust löscht sie.
 */
@TauriPlugin
class NativPlugin(private val activity: Activity) : Plugin(activity) {
  private val hintergrund = Executors.newSingleThreadExecutor()
  private val eingang = File(activity.cacheDir, "belege")
  // nicht im Cache: Geteiltes soll auch bis zur Einrichtung bzw. zum Entsperren erhalten bleiben
  private val geteilt = File(activity.filesDir, "geteilt")
  private var webView: WebView? = null
  private var foto: File? = null
  /** ML Kit nur mit Zustimmung; je Aufruf von Rust mitgegeben */
  @Volatile private var mlkit = false
  private var mlkitGestartet = false
  /** nur im Hintergrund-Thread benutzt */
  private val teilenFehler = mutableListOf<Throwable>()

  override fun load(webView: WebView) {
    this.webView = webView
    aufnehmen(activity.intent)
  }

  override fun onNewIntent(intent: Intent) {
    aufnehmen(intent)
  }

  /**
   * Übernimmt die Zustimmung aus den Argumenten und startet ML Kit erst dann. Der automatische Start beim
   * Öffnen der App ist im Manifest abgeschaltet: Ohne Zustimmung läuft kein Code von ML Kit.
   */
  @Synchronized
  private fun zustimmung(invoke: Invoke) {
    mlkit = invoke.parseArgs(MlKitArgs::class.java).mlkit
    if (mlkit && !mlkitGestartet) {
      MlKit.initialize(activity.applicationContext)
      mlkitGestartet = true
    }
  }

  // ---------------------------------------------------------------- Teilen an Belegbar

  private fun aufnehmen(intent: Intent?) {
    if (intent == null || (intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return
    val uris: List<Uri> = when (intent.action) {
      Intent.ACTION_SEND -> listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
      Intent.ACTION_SEND_MULTIPLE ->
        IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java).orEmpty()
      else -> return
    }
    // nicht noch einmal, wenn die Activity neu erzeugt wird
    intent.action = Intent.ACTION_MAIN
    intent.removeExtra(Intent.EXTRA_STREAM)
    hintergrund.execute {
      for (uri in uris) {
        try {
          // nur fremde Inhalte: file:// oder der eigene FileProvider würden private Dateien der App öffnen
          if (uri.scheme != ContentResolver.SCHEME_CONTENT || uri.authority.orEmpty().startsWith(activity.packageName)) {
            val adresse = "${uri.scheme}://${uri.authority}"
            throw NativFehler("nicht erlaubte Adresse $adresse", "address not allowed: $adresse")
          }
          kopieren(uri, geteilt)
        } catch (e: Exception) {
          Log.w(TAG, "Geteilte Datei nicht übernommen: $e")
          teilenFehler.add(e)
        }
      }
      activity.runOnUiThread { webView?.evaluateJavascript("window.dispatchEvent(new Event('belegbar-teilen'))", null) }
    }
  }

  /** Geteilte Dateien, die noch nicht im Eingang liegen. Wartet auf laufendes Kopieren (ein Thread). */
  @Command
  fun geteilt(invoke: Invoke) = imHintergrund(invoke) {
    zustimmung(invoke)
    val fertig = geteilt.listFiles().orEmpty().filter { it.isDirectory && !it.name.endsWith(UNFERTIG) }.sortedBy { it.lastModified() }
    antwort(fertig.flatMap { it.listFiles().orEmpty().toList() }.map { mitText(it) }).apply {
      val en = englisch(invoke)
      put("fehler", JSONArray(teilenFehler.map { (if (en) "Shared file not added: " else "Geteilte Datei nicht übernommen: ") + meldung(it, en) }))
      teilenFehler.clear()
    }
  }

  // ---------------------------------------------------------------- Scannen und Bilder wählen

  @Command
  fun scannen(invoke: Invoke) {
    zustimmung(invoke)
    if (!mlkit) {
      fotografieren(invoke)
      return
    }
    val optionen = GmsDocumentScannerOptions.Builder()
      .setScannerMode(GmsDocumentScannerOptions.SCANNER_MODE_FULL)
      .setGalleryImportAllowed(true)
      .setPageLimit(20)
      .setResultFormats(GmsDocumentScannerOptions.RESULT_FORMAT_PDF, GmsDocumentScannerOptions.RESULT_FORMAT_JPEG)
      .build()
    val scanner = GmsDocumentScanning.getClient(optionen)
    val kamera = { grund: Any? ->
      Log.w(TAG, "Dokumentscanner nicht verfügbar, stattdessen Kamera: $grund")
      fotografieren(invoke)
    }
    modulBereit(scanner) { grund ->
      if (grund != null) {
        kamera(grund)
      } else {
        scanner.getStartScanIntent(activity)
          .addOnSuccessListener { startIntentSenderForResult(invoke, IntentSenderRequest.Builder(it).build(), "gescannt") }
          .addOnFailureListener { kamera(it) }
      }
    }
  }

  /**
   * Der Scanner ist ein Modul der Google-Play-Dienste, das beim ersten Mal geladen wird. Ohne diese
   * Prüfung endete der Scan bei fehlendem Modul (z. B. ohne Play Store) auf einer Fehlerseite von Google.
   * `fertig` läuft genau einmal auf dem Hauptthread: `null` = bereit, sonst der Grund.
   */
  private fun modulBereit(modul: OptionalModuleApi, fertig: (Any?) -> Unit) {
    val client = ModuleInstall.getClient(activity)
    val uhr = Handler(Looper.getMainLooper())
    var listener: InstallStatusListener? = null
    var erledigt = false
    val ende = { grund: Any? ->
      if (!erledigt) {
        erledigt = true
        uhr.removeCallbacksAndMessages(null)
        listener?.let { client.unregisterListener(it) }
        fertig(grund)
      }
    }
    client.areModulesAvailable(modul)
      .addOnFailureListener { ende(it) }
      .addOnSuccessListener { stand ->
        if (stand.areModulesAvailable()) {
          ende(null)
          return@addOnSuccessListener
        }
        val l = InstallStatusListener { s ->
          when (s.installState) {
            InstallState.STATE_COMPLETED -> ende(null)
            InstallState.STATE_FAILED, InstallState.STATE_CANCELED -> ende("Modul nicht geladen (Fehler ${s.errorCode})")
          }
        }
        listener = l
        uhr.postDelayed({ ende("Modul nach ${MODUL_WARTEN_MS / 1000} s nicht geladen") }, MODUL_WARTEN_MS)
        client.installModules(ModuleInstallRequest.newBuilder().addApi(modul).setListener(l).build())
          .addOnSuccessListener { if (it.areModulesAlreadyInstalled()) ende(null) }
          .addOnFailureListener { ende(it) }
      }
  }

  @ActivityCallback
  fun gescannt(invoke: Invoke, ergebnis: ActivityResult) {
    val scan = GmsDocumentScanningResult.fromActivityResultIntent(ergebnis.data)
    val pdf = scan?.pdf
    if (ergebnis.resultCode != Activity.RESULT_OK || pdf == null) {
      invoke.reject("abgebrochen", ABGEBROCHEN)
      return
    }
    imHintergrund(invoke) {
      val datei = kopieren(pdf.uri, eingang, "Scan.pdf")
      val text = scan.pages.orEmpty().take(MAX_SEITEN_TEXT).joinToString("\n") { erkennen(InputImage.fromFilePath(activity, it.imageUri)) }
      antwort(listOf(eintrag(datei, text)))
    }
  }

  /** Ohne Zustimmung zu ML Kit oder ohne Google-Play-Dienste: ein Foto mit der Kamera-App. */
  private fun fotografieren(invoke: Invoke) {
    try {
      val datei = File(File(eingang, UUID.randomUUID().toString()).apply { mkdirs() }, "Foto.jpg")
      val ziel = FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", datei)
      foto = datei
      val intent = Intent(MediaStore.ACTION_IMAGE_CAPTURE)
        .putExtra(MediaStore.EXTRA_OUTPUT, ziel)
        .addFlags(Intent.FLAG_GRANT_WRITE_URI_PERMISSION)
      startActivityForResult(invoke, intent, "fotografiert")
    } catch (e: Exception) {
      invoke.reject((if (englisch(invoke)) "No camera app available: " else "Keine Kamera-App verfügbar: ") + e.message)
    }
  }

  @ActivityCallback
  fun fotografiert(invoke: Invoke, ergebnis: ActivityResult) {
    val datei = foto
    foto = null
    if (ergebnis.resultCode != Activity.RESULT_OK || datei == null || datei.length() == 0L) {
      datei?.parentFile?.deleteRecursively()
      invoke.reject("abgebrochen", ABGEBROCHEN)
      return
    }
    imHintergrund(invoke) { antwort(listOf(mitText(datei))) }
  }

  @Command
  fun bilder(invoke: Invoke) {
    zustimmung(invoke)
    val auswahl = PickMultipleVisualMedia(MAX_BILDER).createIntent(activity, PickVisualMediaRequest(PickVisualMedia.ImageOnly))
    startActivityForResult(invoke, auswahl, "bilderGewaehlt")
  }

  @ActivityCallback
  fun bilderGewaehlt(invoke: Invoke, ergebnis: ActivityResult) {
    val uris = PickMultipleVisualMedia(MAX_BILDER).parseResult(ergebnis.resultCode, ergebnis.data)
    if (uris.isEmpty()) {
      invoke.reject("abgebrochen", ABGEBROCHEN)
      return
    }
    imHintergrund(invoke) { antwort(uris.map { mitText(kopieren(it, eingang)) }) }
  }

  // ---------------------------------------------------------------- Vorschau und Sichtschutz

  /** Seiten eines PDF als JPEG (data:-URLs) – das WebView von Android zeigt keine PDFs an. */
  @Command
  fun pdfSeiten(invoke: Invoke) {
    val pfad = invoke.parseArgs(PfadArgs::class.java).pfad
    imHintergrund(invoke) {
      val seiten = JSONArray()
      pdfRendern(File(pfad), MAX_SEITEN_VORSCHAU) {
        val puffer = ByteArrayOutputStream()
        it.compress(Bitmap.CompressFormat.JPEG, 80, puffer)
        seiten.put("data:image/jpeg;base64," + Base64.encodeToString(puffer.toByteArray(), Base64.NO_WRAP))
      }
      JSObject().apply { put("seiten", seiten) }
    }
  }

  /** Mit App-Sperre: kein Vorschaubild der Buchhaltung in der Liste der letzten Apps. */
  @Command
  fun sichtschutz(invoke: Invoke) {
    val an = invoke.parseArgs(SichtschutzArgs::class.java).an
    activity.runOnUiThread {
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        activity.setRecentsScreenshotEnabled(!an)
      } else if (an) {
        activity.window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
      } else {
        activity.window.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
      }
      invoke.resolve()
    }
  }

  // ---------------------------------------------------------------- Hilfen

  private fun englisch(invoke: Invoke) = invoke.parseArgs(SprachArgs::class.java).sprache == "en"

  private fun meldung(e: Throwable, englisch: Boolean): String =
    if (e is NativFehler) (if (englisch) e.en else e.de) else e.message ?: e.toString()

  private fun imHintergrund(invoke: Invoke, arbeit: () -> JSObject) {
    hintergrund.execute {
      try {
        invoke.resolve(arbeit())
      } catch (e: Throwable) { // auch OutOfMemoryError bei riesigen Bildern
        Log.w(TAG, "fehlgeschlagen", e)
        invoke.reject(meldung(e, englisch(invoke)))
      }
    }
  }

  private fun antwort(dateien: List<JSObject>) = JSObject().apply { put("dateien", JSONArray(dateien)) }

  private fun eintrag(datei: File, text: String?) = JSObject().apply {
    put("pfad", datei.path)
    put("name", datei.name)
    text?.takeIf { it.isNotBlank() }?.let { put("text", it) }
  }

  /** Mit erkanntem Text; gelingt das Erkennen nicht, kommt die Datei trotzdem in den Eingang. */
  private fun mitText(datei: File): JSObject {
    if (!mlkit) return eintrag(datei, null)
    val text = try {
      when {
        istPdf(datei) -> buildString { pdfRendern(datei, MAX_SEITEN_TEXT) { append(erkennen(InputImage.fromBitmap(it, 0))).append('\n') } }
        istBild(datei) -> erkennen(InputImage.fromFilePath(activity, Uri.fromFile(datei)))
        else -> null
      }
    } catch (e: Throwable) {
      Log.w(TAG, "Texterkennung fehlgeschlagen", e)
      null
    }
    return eintrag(datei, text)
  }

  /**
   * Erkennt Text und setzt ihn zeilenweise zusammen: ML Kit liefert Spalten (Artikel links, Beträge
   * rechts) als getrennte Blöcke; was auf gleicher Höhe steht, gehört in eine Zeile.
   */
  private fun erkennen(bild: InputImage): String {
    val erkenner = TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
    val text = try {
      Tasks.await(erkenner.process(bild))
    } finally {
      erkenner.close()
    }
    val zeilen = mutableListOf<MutableList<Text.Line>>()
    for (teil in text.textBlocks.flatMap { it.lines }.filter { it.boundingBox != null }.sortedBy { it.boundingBox!!.centerY() }) {
      val r = teil.boundingBox!!
      val letzte = zeilen.lastOrNull()?.last()?.boundingBox
      if (letzte != null && r.centerY() - letzte.centerY() < minOf(r.height(), letzte.height()) * 0.5) zeilen.last().add(teil)
      else zeilen.add(mutableListOf(teil))
    }
    return zeilen.joinToString("\n") { z -> z.sortedBy { it.boundingBox!!.left }.joinToString("   ") { it.text } }
  }

  private fun pdfRendern(datei: File, hoechstens: Int, seite: (Bitmap) -> Unit) {
    ParcelFileDescriptor.open(datei, ParcelFileDescriptor.MODE_READ_ONLY).use { fd ->
      PdfRenderer(fd).use { pdf ->
        for (i in 0 until minOf(pdf.pageCount, hoechstens)) {
          pdf.openPage(i).use { p ->
            val hoehe = (BREITE.toLong() * p.height / p.width.coerceAtLeast(1)).coerceIn(1, 4L * BREITE).toInt()
            val bild = Bitmap.createBitmap(BREITE, hoehe, Bitmap.Config.ARGB_8888)
            bild.eraseColor(Color.WHITE)
            p.render(bild, null, null, PdfRenderer.Page.RENDER_MODE_FOR_DISPLAY)
            seite(bild)
            bild.recycle()
          }
        }
      }
    }
  }

  private fun anfang(datei: File, n: Int): ByteArray {
    val puffer = ByteArray(n)
    val gelesen = datei.inputStream().use { it.read(puffer) }
    return puffer.copyOf(maxOf(gelesen, 0))
  }

  private fun istPdf(datei: File) = String(anfang(datei, 1024), Charsets.ISO_8859_1).contains("%PDF-")

  private fun istBild(datei: File): Boolean {
    val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(datei.path, o)
    return o.outWidth > 0
  }

  /**
   * Kopiert einen Inhalt nach `ziel/<zufällig>/<Name>`. Der Ordner bekommt seinen endgültigen Namen erst,
   * wenn die Datei vollständig ist. Andere Bildformate (HEIC, WebP) werden zu JPEG.
   */
  private fun kopieren(uri: Uri, ziel: File, name: String? = null): File {
    val ordner = File(ziel, UUID.randomUUID().toString())
    val halb = File(ziel, ordner.name + UNFERTIG).apply { mkdirs() }
    try {
      var datei = File(halb, dateiname(name ?: anzeigename(uri)))
      val quelle = activity.contentResolver.openInputStream(uri) ?: throw NativFehler("nicht lesbar", "can’t be read")
      quelle.use { ein ->
        datei.outputStream().use { aus ->
          val puffer = ByteArray(64 * 1024)
          var summe = 0L
          while (true) {
            val n = ein.read(puffer)
            if (n < 0) break
            summe += n
            if (summe > MAX_BYTES) throw NativFehler("größer als 32 MB", "larger than 32 MB")
            aus.write(puffer, 0, n)
          }
        }
      }
      datei = alsJpeg(datei)
      if (!halb.renameTo(ordner)) throw NativFehler("Umbenennen fehlgeschlagen", "renaming failed")
      return File(ordner, datei.name)
    } catch (e: Throwable) {
      halb.deleteRecursively()
      throw e
    }
  }

  private fun alsJpeg(datei: File): File {
    val o = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeFile(datei.path, o)
    if (o.outMimeType == null || o.outMimeType == "image/jpeg" || o.outMimeType == "image/png") return datei
    val bild = BitmapFactory.decodeFile(datei.path) ?: return datei
    val jpg = File(datei.parentFile, datei.nameWithoutExtension + ".jpg")
    jpg.outputStream().use { bild.compress(Bitmap.CompressFormat.JPEG, 92, it) }
    bild.recycle()
    if (jpg != datei) datei.delete()
    return jpg
  }

  private fun anzeigename(uri: Uri): String =
    activity.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use {
      if (it.moveToFirst()) it.getString(0) else null
    } ?: "Beleg"

  /** Der Name kommt von einer fremden App: keine Pfadteile. */
  private fun dateiname(name: String): String {
    val sauber = name.replace(Regex("[/\\\\\\p{Cntrl}]"), "_").take(100)
    return if (sauber.isBlank() || sauber.all { it == '.' }) "Beleg" else sauber
  }

  private companion object {
    const val TAG = "Belegbar"
    const val ABGEBROCHEN = "ABGEBROCHEN"
    const val UNFERTIG = ".teil"
    const val MAX_BYTES = 32L * 1024 * 1024
    const val MAX_BILDER = 10
    const val MODUL_WARTEN_MS = 30_000L
    const val MAX_SEITEN_TEXT = 3
    const val MAX_SEITEN_VORSCHAU = 10
    const val BREITE = 1240
  }
}
