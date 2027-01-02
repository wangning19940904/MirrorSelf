package app.mirrorself.android.ui

import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContract
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.consumeWindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Badge
import androidx.compose.material3.BadgedBox
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.NavigationDrawerItem
import androidx.compose.material3.NavigationRailItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.viewmodel.compose.viewModel
import app.mirrorself.android.R
import app.mirrorself.android.data.HomeError
import app.mirrorself.android.data.Original
import app.mirrorself.android.data.SignIn
import app.mirrorself.android.data.SignInRequired
import app.mirrorself.android.mirrorSelf
import java.io.IOException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

@Composable
fun App(model: AppModel = viewModel()) {
    val app = LocalContext.current.mirrorSelf
    val state by app.accounts.state.collectAsStateWithLifecycle()
    Surface(color = MaterialTheme.colorScheme.background, modifier = Modifier.fillMaxSize()) {
        when (val s = state) {
            SignIn.Starting -> Unit
            is SignIn.Out -> {
                LaunchedEffect(Unit) { model.signedOut() }
                SignInScreen(app.accounts, s)
            }
            is SignIn.In -> {
                val home = remember(s.session) { model.homeFor(s.session, app.http, app.accounts::refused) }
                key(home) { Shell(model, home) }
            }
        }
    }
}

/** What a section can ask the shell for. */
class Actions(val open: (Section) -> Unit, val metric: (String) -> Unit, val original: (rawId: String, name: String?) -> Unit)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Shell(model: AppModel, home: HomeModel) {
    val snackbar = remember { SnackbarHostState() }
    val saveOriginal = rememberOriginalSaver(home)
    val actions = remember(home) {
        Actions(
            open = model::open,
            metric = { code ->
                home.metrics.select(MetricChoice(code, range = home.metrics.choice.range))
                model.open(Section.Metrics)
            },
            original = saveOriginal,
        )
    }
    BackHandler(enabled = model.stack.size > 1, onBack = model::back)
    LaunchedEffect(model.section) { home.visit(model.section) }
    LaunchedEffect(home.notice) {
        home.notice?.let {
            snackbar.showSnackbar(it)
            home.notice = null
        }
    }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val compact = maxWidth < 600.dp
        val roomy = maxWidth >= 1000.dp
        Row(Modifier.fillMaxSize()) {
            if (!compact) SideNavigation(model, home.waiting, named = roomy)
            Scaffold(
                modifier = Modifier.weight(1f),
                contentWindowInsets = WindowInsets.safeDrawing.only(if (compact) WindowInsetsSides.Horizontal + WindowInsetsSides.Top else WindowInsetsSides.End + WindowInsetsSides.Vertical),
                topBar = {
                    TopAppBar(
                        title = { Text(model.section.title, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        navigationIcon = {
                            val fromBar = if (compact) Section.inBar else Section.all
                            if (model.section !in fromBar || model.stack.size > 2) {
                                IconButton(onClick = model::back) { Icon(painterResource(R.drawable.ic_back), "Back") }
                            }
                        },
                        colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background, scrolledContainerColor = MaterialTheme.colorScheme.background),
                    )
                },
                bottomBar = { if (compact) BottomNavigation(model, home.waiting) },
                snackbarHost = { SnackbarHost(snackbar) },
            ) { padding ->
                Box(Modifier.padding(padding).consumeWindowInsets(padding).fillMaxSize()) {
                    // Each section starts at its top, but a rotation keeps the place.
                    key(model.section) { SectionBody(model.section, home, actions) }
                }
            }
        }
    }
}

@Composable
private fun SectionBody(section: Section, home: HomeModel, actions: Actions) = when (section) {
    Section.Overview -> OverviewScreen(home, actions)
    Section.Timeline -> TimelineScreen(home.timeline)
    Section.Metrics -> MetricsScreen(home.metrics)
    Section.Money -> MoneyScreen(home.money)
    Section.Labs -> LabsScreen(home.labs, actions)
    Section.Review -> ReviewScreen(home, actions)
    Section.Files -> FilesScreen(home, actions)
    Section.Search -> SearchScreen(home.search, actions)
    Section.Audit -> AuditScreen(home.audit)
    Section.Account -> AccountScreen(home)
    Section.More -> MoreScreen(home.waiting, actions)
}

@Composable
private fun SectionIcon(section: Section, waiting: Int) {
    val icon = @Composable { Icon(painterResource(section.icon), contentDescription = null) }
    val counted = section == Section.Review || section == Section.More
    if (!counted || waiting == 0) icon() else BadgedBox(badge = { WaitingBadge(waiting) }) { icon() }
}

@Composable
private fun WaitingBadge(waiting: Int) {
    Badge(
        containerColor = LocalPalette.current.warnSoft,
        contentColor = LocalPalette.current.warn,
        modifier = Modifier.semantics { contentDescription = "$waiting waiting for review" },
    ) { Text("$waiting", fontWeight = FontWeight.Bold) }
}

@Composable
private fun BottomNavigation(model: AppModel, waiting: Int) {
    val current = model.section.takeIf { it in Section.inBar } ?: Section.More
    // Five names side by side have no room to grow with very large text.
    val density = LocalDensity.current
    CompositionLocalProvider(LocalDensity provides Density(density.density, density.fontScale.coerceAtMost(1.3f))) { Bar(model, current, waiting) }
}

@Composable
private fun Bar(model: AppModel, current: Section, waiting: Int) {
    NavigationBar(containerColor = MaterialTheme.colorScheme.surfaceContainerLow) {
        for (section in Section.inBar) {
            NavigationBarItem(
                selected = section == current,
                onClick = { model.switchTo(section) },
                icon = { SectionIcon(section, waiting) },
                label = { Text(section.title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
            )
        }
    }
}

/** A rail with every section, and a list with names where there is room for one. */
@Composable
private fun SideNavigation(model: AppModel, waiting: Int, named: Boolean) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainerLow) {
        Row {
            Column(
                Modifier.fillMaxHeight().windowInsetsPadding(WindowInsets.safeDrawing.only(WindowInsetsSides.Start + WindowInsetsSides.Vertical))
                    .verticalScroll(rememberScrollState()).then(if (named) Modifier.width(232.dp).padding(12.dp) else Modifier.width(96.dp).padding(vertical = 8.dp)),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                for (section in Section.all) {
                    val selected = section == model.section
                    if (named) {
                        NavigationDrawerItem(
                            label = { Text(section.title) },
                            icon = { Icon(painterResource(section.icon), contentDescription = null) },
                            badge = { if (section == Section.Review && waiting > 0) WaitingBadge(waiting) },
                            selected = selected,
                            onClick = { model.switchTo(section) },
                            modifier = Modifier.heightIn(max = 64.dp),
                        )
                    } else {
                        NavigationRailItem(
                            selected = selected,
                            onClick = { model.switchTo(section) },
                            icon = { SectionIcon(section, waiting) },
                            label = { Text(section.title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        )
                    }
                }
            }
            VerticalDivider(color = LocalPalette.current.line)
        }
    }
}

@Composable
private fun MoreScreen(waiting: Int, actions: Actions) {
    PageList {
        item {
            Panel {
                Divided(Section.behindMore) { section ->
                    Row(
                        Modifier.fillMaxWidth().clickable(role = Role.Button) { actions.open(section) }.heightIn(min = 56.dp).padding(vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(painterResource(section.icon), contentDescription = null, tint = LocalPalette.current.muted, modifier = Modifier.size(24.dp))
                        Text(section.title, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.weight(1f).padding(horizontal = 16.dp))
                        if (section == Section.Review && waiting > 0) Pill("$waiting waiting", Tone.Warn)
                    }
                }
            }
        }
    }
}

/**
 * Saves an original where the user chooses. The home is asked once: its answer
 * names the file, and the bytes are read when the place is known.
 */
@Composable
private fun rememberOriginalSaver(home: HomeModel): (String, String?) -> Unit {
    val context = LocalContext.current.applicationContext
    val launcher = rememberLauncherForActivityResult(CreateFile) { target ->
        val original = home.original
        home.original = null
        home.scope.launch {
            when {
                target == null -> original?.close()
                // The app was ended while the picker was open.
                original == null -> home.notice = discard(context, target)
                else -> home.notice = original.use { save(context, it, target) }
            }
        }
    }
    return remember(home) {
        { rawId: String, name: String? ->
            home.scope.launch {
                try {
                    val original = home.api.original(rawId, name)
                    home.original?.close()
                    home.original = original
                    launcher.launch(original.name to original.mime)
                } catch (_: SignInRequired) {
                } catch (e: HomeError) {
                    home.notice = e.message
                } catch (_: ActivityNotFoundException) {
                    home.original?.close()
                    home.original = null
                    home.notice = "This phone has no app to save files with."
                }
            }
        }
    }
}

private suspend fun save(context: Context, original: Original, target: Uri): String = withContext(Dispatchers.IO) {
    try {
        context.contentResolver.openOutputStream(target, "wt")?.use { original.copyTo(it) } ?: throw IOException()
        "Saved ${original.name}."
    } catch (_: IOException) {
        discard(context, target)
    } catch (_: SecurityException) {
        discard(context, target)
    }
}

/** Takes back the file the picker made, so no half of an original stays behind. */
private suspend fun discard(context: Context, target: Uri): String = withContext(Dispatchers.IO) {
    try {
        DocumentsContract.deleteDocument(context.contentResolver, target)
    } catch (_: Exception) {
        // Some places do not let a file be deleted again.
    }
    "The file could not be saved. Try again."
}

private object CreateFile : ActivityResultContract<Pair<String, String>, Uri?>() {
    override fun createIntent(context: Context, input: Pair<String, String>): Intent =
        Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType(input.second).putExtra(Intent.EXTRA_TITLE, input.first)

    override fun parseResult(resultCode: Int, intent: Intent?): Uri? = intent?.data
}
