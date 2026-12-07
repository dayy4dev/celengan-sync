package id.celengansync.nativeapp

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.runtime.LaunchedEffect
import kotlinx.coroutines.delay

class MainActivity : ComponentActivity() {
    private lateinit var store: AppStore

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        store = AppStore(applicationContext)
        setContent {
            CelenganTheme(dark = store.darkTheme) {
                LaunchedEffect(Unit) { store.bootstrap() }
                // Foreground-only probe; a tap-driven sync leaves a second device silent.
                LaunchedEffect(store.email) {
                    while (true) {
                        store.pollRemoteChanges()
                        delay(15_000)
                    }
                }
                AppRoot(store)
            }
        }
    }

    override fun onResume() {
        super.onResume()
        store.setForeground(true)
    }

    override fun onPause() {
        super.onPause()
        store.setForeground(false)
    }
}
