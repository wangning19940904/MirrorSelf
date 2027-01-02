package app.mirrorself.android.ui

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.lifecycle.SavedStateHandle
import androidx.lifecycle.ViewModel
import app.mirrorself.android.R
import app.mirrorself.android.core.ChartPoint
import app.mirrorself.android.core.get
import app.mirrorself.android.core.int
import app.mirrorself.android.core.items
import app.mirrorself.android.core.str
import app.mirrorself.android.data.HomeApi
import app.mirrorself.android.data.HomeError
import app.mirrorself.android.data.Http
import app.mirrorself.android.data.Original
import app.mirrorself.android.data.Session
import app.mirrorself.android.data.SignInRequired
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject

/** The sections of the web console, in its order, and the two this app adds. */
enum class Section(val title: String, val icon: Int) {
    Overview("Overview", R.drawable.ic_overview),
    Timeline("Timeline", R.drawable.ic_timeline),
    Metrics("Metrics", R.drawable.ic_metrics),
    Money("Money", R.drawable.ic_money),
    Labs("Labs", R.drawable.ic_labs),
    Review("Review", R.drawable.ic_review),
    Files("Files", R.drawable.ic_files),
    Search("Search", R.drawable.ic_search),
    Audit("Audit log", R.drawable.ic_audit),
    Account("Account", R.drawable.ic_account),
    More("More", R.drawable.ic_more),
    ;

    companion object {
        /** In the navigation bar of a phone; the rest is behind [More]. */
        val inBar = listOf(Overview, Timeline, Metrics, Money, More)
        val behindMore = listOf(Labs, Review, Files, Search, Audit, Account)
        val all = entries - More
    }
}

/** Something fetched from the home. It is held in memory and nowhere else. */
class Loaded<T : Any>(private val scope: CoroutineScope, private val fetch: suspend () -> T) {
    var value by mutableStateOf<T?>(null)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    var loading by mutableStateOf(false)
        private set
    private var job: Job? = null

    /** Fetches again and shows what was there until the answer is in. */
    fun load() {
        job?.cancel()
        loading = true
        job = scope.launch {
            try {
                value = fetch()
                error = null
            } catch (_: SignInRequired) {
                return@launch
            } catch (e: HomeError) {
                error = e.message
            }
            loading = false
        }
    }

    fun clear() {
        job?.cancel()
        value = null
        error = null
        loading = false
    }
}

enum class Range(val title: String, val from: String) {
    Days30("30 days", "30d"),
    Days90("90 days", "90d"),
    Year("Year", "1y"),
    All("All", "1900-01-01"),
}

enum class Bucket(val title: String) {
    Day("Day"),
    Week("Week"),
    Month("Month"),
    ;

    val key: String get() = name.lowercase()
}

class TimelineModel(private val scope: CoroutineScope, private val api: HomeApi) {
    var types by mutableStateOf("")
        private set
    var range by mutableStateOf(Range.All)
        private set
    val entries = mutableStateListOf<JsonElement>()
    var loading by mutableStateOf(false)
        private set
    var refreshing by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set

    /** Where the next page starts; null at the end, or before the first page. */
    var next by mutableStateOf<Int?>(null)
        private set
    var started by mutableStateOf(false)
        private set
    private var job: Job? = null

    fun filter(types: String = this.types, range: Range = this.range) {
        if (types == this.types && range == this.range) return
        this.types = types
        this.range = range
        entries.clear()
        started = false
        load()
    }

    fun load() = page(0)

    fun more() {
        if (!loading) page(next ?: return)
    }

    private fun page(offset: Int) {
        job?.cancel()
        loading = true
        refreshing = offset == 0 && started
        error = null
        job = scope.launch {
            try {
                val answer = api.get(
                    "timeline", "limit" to "$PAGE", "offset" to "$offset",
                    "types" to types.ifEmpty { null }, "from" to range.from.takeIf { range != Range.All },
                )
                if (offset == 0) entries.clear()
                entries += answer["items"].items
                next = answer["next_offset"].int
                started = true
            } catch (_: SignInRequired) {
                return@launch
            } catch (e: HomeError) {
                error = e.message
            }
            loading = false
            refreshing = false
        }
    }

    private companion object {
        const val PAGE = 150
    }
}

data class MetricChoice(val code: String, val added: List<String> = emptyList(), val range: Range = Range.Days90, val bucket: Bucket = Bucket.Day) {
    val all: List<String> get() = listOf(code) + added
}

class MetricInfo(val code: String, val title: String, val category: String, val bars: Boolean)

class Series(
    val code: String, val title: String, val unit: String?, val stat: String,
    val bars: Boolean, val points: List<ChartPoint>, val summary: JsonElement?,
)

class MetricsPage(val codes: List<MetricInfo>, val choice: MetricChoice, val series: List<Series>)

class MetricsModel(scope: CoroutineScope, private val api: HomeApi) {
    var choice by mutableStateOf(MetricChoice("ms:resting_hr"))
        private set
    private var codes: List<MetricInfo>? = null

    val page = Loaded(scope) {
        val codes = codes ?: api.get("metrics")["items"].items
            .filter { (it["days_with_data"].int ?: 0) > 0 }
            .map { MetricInfo(it["code"].str.orEmpty(), it["display"].str ?: it["code"].str.orEmpty(), it["category"].str.orEmpty(), it["daily_stat"].str == "sum") }
        this.codes = codes.takeIf { it.isNotEmpty() }
        val known = codes.associateBy { it.code }
        // A home without heart rates still has a first metric to show.
        val wanted = choice
        val first = if (wanted.code in known) wanted.code else codes.firstOrNull()?.code
        val shown = wanted.copy(code = first ?: wanted.code, added = wanted.added.filter { it in known && it != first })
        val series = if (first == null) emptyList() else coroutineScope {
            shown.all.map { code -> async { series(code, shown, known.getValue(code)) } }.awaitAll()
        }
        MetricsPage(codes, shown, series)
    }

    /** For a link from another section, which loads the page when it opens. */
    fun select(choice: MetricChoice) {
        this.choice = choice
        page.clear()
    }

    fun choose(choice: MetricChoice) {
        this.choice = choice
        page.load()
    }

    fun refresh() {
        codes = null
        page.load()
    }

    private suspend fun series(code: String, choice: MetricChoice, info: MetricInfo): Series {
        val d = api.get("metrics/$code/series", "from" to choice.range.from, "bucket" to choice.bucket.key)
        return Series(
            code = code, title = d["display"].str ?: info.title, unit = d["unit"].str, stat = d["stat"].str.orEmpty(), bars = info.bars,
            points = ChartPoint.list(d["points"], daily = choice.bucket == Bucket.Day), summary = d["summary"],
        )
    }
}

class MoneyPage(val first: JsonElement, val transactions: List<JsonElement>, val spend: List<ChartPoint>)

class LabsPage(val documents: List<JsonElement>, val comparison: JsonElement, val labs: JsonElement)

class SearchModel(scope: CoroutineScope, api: HomeApi) {
    var query by mutableStateOf("")
        private set
    val results = Loaded(scope) { api.get("search", "q" to query, "limit" to "50") }

    fun search(text: String) {
        query = text.trim()
        results.clear()
        if (query.isNotEmpty()) results.load()
    }
}

class AccountPage(val current: JsonElement?, val sessions: List<JsonElement>?)

/** Everything on screen for one sign-in; it goes away with it. */
class HomeModel(http: Http, val session: Session, onRefused: suspend (Session) -> Unit) {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    val api = HomeApi(http, session, onRefused)

    var waiting by mutableIntStateOf(0)
        private set

    val overview = Loaded(scope) {
        coroutineScope {
            val overview = async { api.get("overview") }
            val notable = async { api.get("timeline", "types" to "metric_deviation", "limit" to "6") }
            overview.await() to notable.await()
        }
    }
    val timeline = TimelineModel(scope, api)
    val metrics = MetricsModel(scope, api)
    val money = Loaded(scope) {
        val transactions = mutableListOf<JsonElement>()
        var first: JsonElement? = null
        var offset: Int? = 0
        // Like the console: at most 2,000 rows.
        for (page in 0 until 20) {
            val answer = api.get("transactions", "limit" to "100", "offset" to "${offset ?: break}")
            first = first ?: answer
            transactions += answer["transactions"].items
            offset = answer["next_offset"].int
        }
        val summary = first["summary"]
        val from = summary["first_date"].str
        val spend = if (from == null) null else api.get("metrics/ms:spend/series", "from" to from, "to" to summary["last_date"].str)
        MoneyPage(first!!, transactions, ChartPoint.list(spend["points"], daily = false))
    }
    val labs = Loaded(scope) {
        coroutineScope {
            val documents = async { api.get("documents") }
            val comparison = async { api.get("labs/compare") }
            val labs = async { api.get("labs") }
            LabsPage(documents.await()["items"].items.sortedBy { it["issued_at"].str.orEmpty() }, comparison.await(), labs.await())
        }
    }
    val review = Loaded(scope) { api.get("review").also { waiting = it["count"].int ?: 0 } }
    val files = Loaded(scope) { api.get("items", "include_text" to "true", "limit" to "100") }
    val search = SearchModel(scope, api)
    val audit = Loaded(scope) { api.get("audit", "limit" to "200") }
    val account = Loaded(scope) {
        // A home from before Google sign-in has no sessions to list.
        val current = orNullIfMissing { api.get("auth/session") }
        AccountPage(current, if (current == null) null else orNullIfMissing { api.get("auth/sessions")["sessions"].items })
    }
    val uploads = Uploads(scope, api) {
        refreshWaiting()
        files.load()
    }

    /** An original that waits for a place to be saved to. */
    var original: Original? = null
    private var shown: Section? = null

    /** What could not be done just now, until it was read. */
    var notice by mutableStateOf<String?>(null)

    /** The lab value, or the session, that a decision is being sent for. */
    var deciding by mutableStateOf<String?>(null)
        private set

    /** Every visit reads the section anew; turning the phone is not a visit. */
    fun visit(section: Section) {
        if (section == shown) return
        shown = section
        load(section)
    }

    private fun load(section: Section) = when (section) {
        Section.Overview -> overview.load()
        Section.Timeline -> timeline.load()
        Section.Metrics -> metrics.page.load()
        Section.Money -> money.load()
        Section.Labs -> labs.load()
        Section.Review -> review.load()
        Section.Files -> files.load()
        Section.Search, Section.More -> Unit
        Section.Audit -> audit.load()
        Section.Account -> account.load()
    }

    /** The count on *Review* is a nicety: an error leaves it as it was. */
    fun refreshWaiting() {
        scope.launch {
            try {
                waiting = api.get("review")["count"].int ?: 0
            } catch (_: HomeError) {
            }
        }
    }

    fun decide(id: String, decision: JsonObject) = act(id) {
        api.post("review/$id", decision)
        review.load()
    }

    fun endSession(id: String) = act(id) {
        api.delete("auth/sessions/$id")
        account.load()
    }

    private fun act(id: String, block: suspend () -> Unit) {
        if (deciding != null) return
        deciding = id
        scope.launch {
            try {
                block()
            } catch (_: SignInRequired) {
            } catch (e: HomeError) {
                notice = e.message
            } finally {
                deciding = null
            }
        }
    }

    fun close() {
        scope.cancel()
        original?.close()
    }

    private suspend fun <T> orNullIfMissing(block: suspend () -> T): T? = try {
        block()
    } catch (e: HomeError) {
        if (e.status == 404) null else throw e
    }
}

/** Survives rotation, and remembers the open section when the process does not. */
class AppModel(private val saved: SavedStateHandle) : ViewModel() {
    var home: HomeModel? = null
        private set

    var stack by mutableStateOf(saved.get<ArrayList<String>>(STACK)?.mapNotNull { name -> Section.entries.find { it.name == name } }?.ifEmpty { null } ?: START)
        private set

    val section: Section get() = stack.last()

    /** The model for [session], made on first use and dropped with the sign-in. */
    fun homeFor(session: Session, http: Http, onRefused: suspend (Session) -> Unit): HomeModel {
        home?.let { if (it.session == session) return it }
        home?.close()
        return HomeModel(http, session, onRefused).also {
            home = it
            it.refreshWaiting()
        }
    }

    fun signedOut() {
        home?.close()
        home = null
        show(START)
    }

    /** From the bar or the rail: back leads to the overview from there. */
    fun switchTo(section: Section) = show(if (section == Section.Overview) START else START + section)

    /** From a link on a screen: back leads to that screen. */
    fun open(section: Section) = show((stack - section) + section)

    fun back() {
        if (stack.size > 1) show(stack.dropLast(1))
    }

    private fun show(stack: List<Section>) {
        this.stack = stack
        saved[STACK] = ArrayList(stack.map { it.name })
    }

    override fun onCleared() {
        home?.close()
    }

    private companion object {
        const val STACK = "sections"
        val START = listOf(Section.Overview)
    }
}
