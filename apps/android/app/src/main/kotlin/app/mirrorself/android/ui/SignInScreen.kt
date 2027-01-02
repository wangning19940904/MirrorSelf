package app.mirrorself.android.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.os.Build
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.core.net.toUri
import androidx.lifecycle.ViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewModelScope
import androidx.lifecycle.viewmodel.compose.viewModel
import app.mirrorself.android.R
import app.mirrorself.android.core.HomeAddress
import app.mirrorself.android.data.Accounts
import app.mirrorself.android.data.HomeError
import app.mirrorself.android.data.SignIn
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch

/** What is typed here is in memory only; the token is never in a saved state. */
class SignInModel : ViewModel() {
    var address by mutableStateOf("")
        private set
    var token by mutableStateOf("")

    /** The home that answered at [address], and whether it offers Google. */
    var home by mutableStateOf<HomeAddress?>(null)
        private set
    var google by mutableStateOf(false)
        private set
    var withToken by mutableStateOf(false)
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
    private var job: Job? = null

    fun type(text: String) {
        address = text
        forget()
    }

    private fun forget() {
        job?.cancel()
        busy = false
        home = null
        google = false
        withToken = false
        token = ""
        error = null
    }

    /** Shows [known], the home used last, and asks it what it offers. */
    fun start(accounts: Accounts, known: String) {
        if (known.isEmpty() || known == address && home != null) return
        address = known
        forget()
        check(accounts)
    }

    fun check(accounts: Accounts) = when (val parsed = accounts.parse(address)) {
        is HomeAddress.Parsed.Refused -> error = parsed.why
        is HomeAddress.Parsed.Ok -> run {
            google = accounts.offersGoogle(parsed.address)
            withToken = !google
            address = parsed.address.toString()
            home = parsed.address
        }
    }

    fun useToken(accounts: Accounts) {
        val home = home ?: return
        run {
            accounts.useToken(home, token)
            token = ""
        }
    }

    fun openGoogle(accounts: Accounts, context: Context) {
        val home = home ?: return
        run {
            val page = accounts.startGoogle(home, deviceModel())
            try {
                openInBrowser(context, page)
            } catch (_: ActivityNotFoundException) {
                throw HomeError("This phone has no browser to sign in with. Use the API token instead.")
            }
        }
    }

    private fun run(block: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        job = viewModelScope.launch {
            try {
                block()
            } catch (e: HomeError) {
                error = e.message
            }
            busy = false
        }
    }
}

/** The make and model, not the name its owner gave the phone. */
private fun deviceModel(): String =
    if (Build.MODEL.startsWith(Build.MANUFACTURER, ignoreCase = true)) Build.MODEL
    else "${Build.MANUFACTURER.replaceFirstChar { it.uppercase() }} ${Build.MODEL}"

/** A Custom Tab: the browser's own process, sign-ins and address bar. */
private fun openInBrowser(context: Context, page: String) {
    val tab = CustomTabsIntent.Builder()
        .setShowTitle(true)
        .setShareState(CustomTabsIntent.SHARE_STATE_OFF)
        .setUrlBarHidingEnabled(false)
        .build()
    CustomTabsClient.getPackageName(context, null)?.let(tab.intent::setPackage)
    tab.launchUrl(context, page.toUri())
}

@Composable
fun SignInScreen(accounts: Accounts, state: SignIn.Out, model: SignInModel = viewModel()) {
    val finishing by accounts.finishing.collectAsStateWithLifecycle()
    LaunchedEffect(state.address) { model.start(accounts, state.address) }
    SignInForm(
        model = model,
        message = state.message,
        busy = model.busy || finishing,
        onCheck = { model.check(accounts) },
        onGoogle = { context -> model.openGoogle(accounts, context) },
        onToken = { model.useToken(accounts) },
    )
}

@Composable
fun SignInForm(model: SignInModel, message: String?, busy: Boolean, onCheck: () -> Unit, onGoogle: (Context) -> Unit, onToken: () -> Unit) {
    val context = LocalContext.current
    val focus = LocalFocusManager.current
    Box(Modifier.fillMaxSize().safeDrawingPadding(), contentAlignment = Alignment.Center) {
        Column(
            Modifier.verticalScroll(rememberScrollState()).widthIn(max = 460.dp).fillMaxWidth().padding(24.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Logo()
                Text("MirrorSelf", style = MaterialTheme.typography.titleLarge, fontWeight = FontWeight.Bold)
            }
            Text("Sign in to your home", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { heading() })
            (model.error ?: message)?.let {
                Text(
                    it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium,
                    modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite },
                )
            }
            OutlinedTextField(
                value = model.address,
                onValueChange = model::type,
                label = { Text("Your home’s address") },
                placeholder = { Text("https://home.example.com") },
                singleLine = true,
                keyboardOptions = KeyboardOptions(
                    capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go,
                ),
                keyboardActions = KeyboardActions(onGo = {
                    focus.clearFocus()
                    onCheck()
                }),
                modifier = Modifier.fillMaxWidth(),
            )
            when {
                model.home == null -> BigButton("Continue", busy, onClick = {
                    focus.clearFocus()
                    onCheck()
                })
                model.google -> {
                    BigButton("Continue with Google", busy, onClick = { onGoogle(context) })
                    if (!model.withToken) {
                        TextButton(onClick = { model.withToken = true }, enabled = !busy, modifier = Modifier.fillMaxWidth()) { Text("Use the API token instead") }
                    }
                }
                else -> Muted("This home does not offer Google sign-in.")
            }
            if (model.withToken) {
                Muted("Paste the API token from the file api.token in the MirrorSelf home, on the computer that runs it.")
                OutlinedTextField(
                    value = model.token,
                    onValueChange = { model.token = it },
                    label = { Text("API token") },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { onToken() }),
                    modifier = Modifier.fillMaxWidth(),
                )
                BigButton("Sign in", busy || model.token.isBlank(), spinning = busy, onClick = onToken)
            }
            Muted("The sign-in is kept encrypted on this phone. Every read is written to the home’s audit log.")
        }
    }
}

@Composable
private fun BigButton(text: String, disabled: Boolean, spinning: Boolean = disabled, onClick: () -> Unit) {
    Button(onClick = onClick, enabled = !disabled, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) {
        if (spinning) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(text)
    }
}

/** The app icon, cut like the console's logo. */
@Composable
fun Logo() {
    Box(Modifier.size(32.dp).clip(RoundedCornerShape(9.dp)), contentAlignment = Alignment.Center) {
        Image(painterResource(R.drawable.ic_launcher_background), contentDescription = null, modifier = Modifier.fillMaxSize())
        // The mark fills the middle of its layer, as a launcher expects.
        Image(painterResource(R.drawable.ic_launcher_foreground), contentDescription = null, modifier = Modifier.requiredSize(48.dp))
    }
}
