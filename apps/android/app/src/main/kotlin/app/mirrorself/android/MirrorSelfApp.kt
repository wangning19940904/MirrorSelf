package app.mirrorself.android

import android.app.Application
import android.content.Context
import app.mirrorself.android.data.Accounts
import app.mirrorself.android.data.Http
import app.mirrorself.android.data.KeystoreSealer
import app.mirrorself.android.data.SealedFiles
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

class MirrorSelfApp : Application() {
    /** For what must finish although the screen that asked for it is gone. */
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val http by lazy { Http() }
    val accounts by lazy {
        Accounts(
            files = SealedFiles(File(noBackupFilesDir, "sealed"), KeystoreSealer()),
            http = http,
            emulatorHost = BuildConfig.ALLOW_EMULATOR_HOST,
        )
    }

    override fun onCreate() {
        super.onCreate()
        scope.launch { accounts.load() }
    }
}

val Context.mirrorSelf: MirrorSelfApp get() = applicationContext as MirrorSelfApp
