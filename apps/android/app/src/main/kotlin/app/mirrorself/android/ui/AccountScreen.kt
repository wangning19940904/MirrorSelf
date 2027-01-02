package app.mirrorself.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.mirrorself.android.BuildConfig
import app.mirrorself.android.R
import app.mirrorself.android.core.bool
import app.mirrorself.android.core.get
import app.mirrorself.android.core.str
import app.mirrorself.android.mirrorSelf
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement

private val CLIENTS = mapOf("web" to "Web console", "ios" to "iPhone", "macos" to "Mac", "android" to "Android")

@Composable
fun AccountScreen(home: HomeModel) {
    val app = LocalContext.current.mirrorSelf
    var leaving by remember { mutableStateOf(false) }
    // The way out is there whether or not the home answers: it may have moved.
    LoadedPage(home.account, subtitle = null, without = { item { SignedInHere(home, null) { leaving = true } } }) { page ->
        item { SignedInHere(home, page.current) { leaving = true } }
        item {
            val others = page.sessions?.filterNot { it["current"].bool }
            Panel(title = "Other signed-in devices") {
                when {
                    others == null -> Muted("This home is older than Google sign-in and keeps no list of devices.")
                    others.isEmpty() -> Muted("No other device is signed in with Google.")
                    else -> Divided(others) { Device(it, enabled = home.deciding == null) { home.endSession(it["session_id"].str.orEmpty()) } }
                }
            }
        }
        item { Muted("MirrorSelf for Android ${BuildConfig.VERSION_NAME}. Nothing from your home is stored on this phone, except files you save.") }
    }
    if (leaving) {
        AlertDialog(
            onDismissRequest = { leaving = false },
            title = { Text("Sign out?") },
            text = { Text(if (home.session.google) "This phone forgets its sign-in, and the home ends the session." else "This phone forgets the API token. You need it again to sign in.") },
            confirmButton = {
                TextButton(onClick = {
                    leaving = false
                    app.scope.launch { app.accounts.signOut() }
                }) { Text("Sign out") }
            },
            dismissButton = { TextButton(onClick = { leaving = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun SignedInHere(home: HomeModel, current: JsonElement?, onLeave: () -> Unit) {
    val format = LocalFormat.current
    val google = current["method"].str?.let { it == "google" } ?: home.session.google
    Panel(title = "Signed in") {
        Text(
            if (google) current["email"].str ?: home.session.email ?: "With Google" else "With the API token",
            style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.SemiBold,
        )
        Muted("to ${home.session.home}")
        current["expires_at"].str?.let { Muted("Ends ${format.date(it)}, unless the app is used before then.") }
        OutlinedButton(onClick = onLeave, modifier = Modifier.padding(top = 10.dp)) { Text("Sign out") }
    }
}

@Composable
private fun Device(session: JsonElement, enabled: Boolean, onEnd: () -> Unit) {
    val format = LocalFormat.current
    var ending by remember { mutableStateOf(false) }
    val name = session["device"].str?.takeIf { it.isNotEmpty() } ?: "Unnamed device"
    Row(Modifier.padding(vertical = 10.dp), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        val computer = session["client"].str in setOf("web", "macos")
        Icon(painterResource(if (computer) R.drawable.ic_computer else R.drawable.ic_device), contentDescription = null, tint = LocalPalette.current.muted)
        Column(Modifier.weight(1f)) {
            Text(name, style = MaterialTheme.typography.bodyLarge)
            Muted(listOfNotNull(CLIENTS[session["client"].str] ?: session["client"].str, session["email"].str).joinToString(" · "))
            Muted("Last used ${format.stamp(session["last_used_at"].str)}")
            OutlinedButton(onClick = { ending = true }, enabled = enabled, modifier = Modifier.padding(top = 4.dp)) { Text("End session") }
        }
    }
    if (ending) {
        AlertDialog(
            onDismissRequest = { ending = false },
            title = { Text("End this session?") },
            text = { Text("$name has to sign in again to open this home.") },
            confirmButton = {
                TextButton(onClick = {
                    ending = false
                    onEnd()
                }) { Text("End session") }
            },
            dismissButton = { TextButton(onClick = { ending = false }) { Text("Cancel") } },
        )
    }
}
