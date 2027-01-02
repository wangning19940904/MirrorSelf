package app.mirrorself.android

import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import app.mirrorself.android.ui.App
import app.mirrorself.android.ui.MirrorSelfTheme

class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        hideFromRecents()
        setContent { MirrorSelfTheme { App() } }
    }
}
