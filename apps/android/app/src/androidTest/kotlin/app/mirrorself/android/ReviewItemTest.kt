package app.mirrorself.android

import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.hasAnyAncestor
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isDialog
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextReplacement
import androidx.test.ext.junit.runners.AndroidJUnit4
import app.mirrorself.android.ui.Actions
import app.mirrorself.android.ui.MirrorSelfTheme
import app.mirrorself.android.ui.ReviewItem
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class ReviewItemTest {
    @get:Rule
    val compose = createComposeRule()

    private val sent = mutableListOf<JsonObject>()

    private fun show(item: String) = compose.setContent {
        MirrorSelfTheme { ReviewItem(Json.parseToJsonElement(item), true, Actions({}, {}, { _, _ -> })) { sent += it } }
    }

    private fun decisions(vararg json: String) = assertEquals(json.map(Json::parseToJsonElement), sent.toList())

    private val urea = """{"analyte_name_as_printed":"Made-up urea","value":4.12345,"unit":"mmol/L","reasons":["low_confidence"]}"""

    @Test
    fun a_value_is_never_rounded_and_can_be_confirmed() {
        show(urea)
        compose.onNodeWithText("4.12345 mmol/L").assertIsDisplayed()
        compose.onNodeWithText("Confirm").performClick()
        decisions("""{"action":"confirm"}""")
    }

    @Test
    fun rejecting_asks_first() {
        show(urea)
        compose.onNodeWithText("Reject").performClick()
        compose.onNodeWithText("Reject this value?").assertIsDisplayed()
        decisions()
        compose.onNodeWithText("Cancel").performClick()
        decisions()
        compose.onNodeWithText("Reject").performClick()
        compose.onNode(hasText("Reject") and hasAnyAncestor(isDialog())).performClick()
        decisions("""{"action":"reject"}""")
    }

    @Test
    fun a_comma_is_refused_and_a_correction_keeps_its_digits() {
        show(urea)
        compose.onNodeWithText("Edit").performClick()
        compose.onNodeWithText("Value").performTextReplacement("4,20")
        compose.onNodeWithText("Save").assertIsNotEnabled()
        compose.onNodeWithText("Value").performTextReplacement("4.2")
        compose.onNodeWithText("Save").assertIsEnabled().performClick()
        decisions("""{"action":"edit","value":4.2,"unit":"mmol/L"}""")
    }

    @Test
    fun text_from_a_report_is_only_text() {
        show("""{"analyte_name_as_printed":"<b>x</b> [tap](https://example.com)","value_text":"neg","reasons":[]}""")
        compose.onNodeWithText("<b>x</b> [tap](https://example.com)").assertIsDisplayed()
    }
}
