package app.mirrorself.android

import android.app.Activity
import android.os.Build
import android.view.WindowManager

/**
 * Keeps the picture of this screen out of the list of recent apps, which the
 * system writes to disk. Before Android 13 that also rules out screenshots.
 */
fun Activity.hideFromRecents() {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
        setRecentsScreenshotEnabled(false)
    } else {
        window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
    }
}
