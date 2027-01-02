package app.mirrorself.android

import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.security.NetworkSecurityPolicy
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith

/** What the installed app may do, as the system sees it. */
@RunWith(AndroidJUnit4::class)
class PolicyTest {
    private val context = InstrumentationRegistry.getInstrumentation().targetContext

    @Test
    fun plain_http_reaches_this_device_only() {
        val policy = NetworkSecurityPolicy.getInstance()
        for (host in listOf("127.0.0.1", "localhost", "::1")) assertTrue(host, policy.isCleartextTrafficPermitted(host))
        for (host in listOf("home.example.com", "192.168.1.10", "10.0.0.1", "127.0.0.1.example.com", "sub.localhost")) {
            assertFalse(host, policy.isCleartextTrafficPermitted(host))
        }
        assertEquals(BuildConfig.ALLOW_EMULATOR_HOST, policy.isCleartextTrafficPermitted("10.0.2.2"))
    }

    @Test
    fun nothing_is_backed_up_and_only_the_network_is_asked_for() {
        assertEquals(0, context.applicationInfo.flags and ApplicationInfo.FLAG_ALLOW_BACKUP)
        @Suppress("DEPRECATION")
        val asked = context.packageManager.getPackageInfo(context.packageName, PackageManager.GET_PERMISSIONS).requestedPermissions.orEmpty()
        // AndroidX declares one of its own, for receivers inside the app.
        assertEquals(listOf("android.permission.INTERNET"), asked.filterNot { it.startsWith(context.packageName) })
    }

    @Test
    fun only_the_apps_own_scheme_opens_the_sign_in_return() {
        fun handlers(address: String): List<String> {
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse(address)).addCategory(Intent.CATEGORY_BROWSABLE).setPackage(context.packageName)
            @Suppress("DEPRECATION")
            return context.packageManager.queryIntentActivities(intent, 0).map { it.activityInfo.name }
        }
        assertEquals(listOf(SignInReturnActivity::class.java.name), handlers("app.mirrorself:/signed-in?code=a&state=b"))
        assertEquals(emptyList<String>(), handlers("https://home.example.com/signed-in"))
    }
}
