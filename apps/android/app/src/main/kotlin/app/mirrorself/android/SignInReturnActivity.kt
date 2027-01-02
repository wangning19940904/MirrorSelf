package app.mirrorself.android

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import kotlinx.coroutines.launch

/**
 * Where the browser comes back to. It has no screen: it hands the address over
 * and brings the app to the front, which closes the browser tab above it.
 */
class SignInReturnActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val returned = intent?.takeIf { it.action == Intent.ACTION_VIEW }?.dataString
        // Android starts this again from the list of recent apps with the old address.
        val again = ((intent?.flags ?: 0) and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0
        if (returned != null && !again && savedInstanceState == null) {
            mirrorSelf.scope.launch { mirrorSelf.accounts.finishGoogle(returned) }
        }
        startActivity(
            Intent(this, MainActivity::class.java)
                .addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP or Intent.FLAG_ACTIVITY_SINGLE_TOP),
        )
        finish()
    }
}
