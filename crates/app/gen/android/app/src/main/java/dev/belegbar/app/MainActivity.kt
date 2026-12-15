package dev.belegbar.app

import android.content.res.Configuration
import android.os.Bundle
import android.view.View
import androidx.activity.enableEdgeToEdge
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // Android-WebViews melden Status- und Navigationsleiste nicht als env(safe-area-inset-*),
    // nur Display-Ausschnitte. Deshalb hier die Oberfläche um Systemleisten, Ausschnitt und
    // Tastatur einrücken – so verdeckt nichts die untere Navigation oder Eingabefelder.
    val inhalt = findViewById<View>(android.R.id.content)
    ViewCompat.setOnApplyWindowInsetsListener(inhalt) { v, insets ->
      val r = insets.getInsets(
        WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.ime()
      )
      v.setPadding(r.left, r.top, r.right, r.bottom)
      WindowInsetsCompat.CONSUMED
    }
  }

  /**
   * Hell/Dunkel bei laufender App: `uiMode` steht in configChanges, die Activity wird also nicht neu
   * erzeugt (die Oberfläche bliebe sonst nicht erhalten). Farben hinter den Systemleisten selbst setzen.
   */
  override fun onConfigurationChanged(newConfig: Configuration) {
    super.onConfigurationChanged(newConfig)
    window.setBackgroundDrawableResource(R.color.belegbar_hintergrund)
    findViewById<View>(android.R.id.content).setBackgroundColor(ContextCompat.getColor(this, R.color.belegbar_hintergrund))
    enableEdgeToEdge()
  }
}
