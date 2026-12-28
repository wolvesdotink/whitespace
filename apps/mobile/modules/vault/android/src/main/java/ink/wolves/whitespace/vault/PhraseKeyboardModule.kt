package ink.wolves.whitespace.vault

import android.content.Context
import android.text.InputType
import android.view.View
import android.view.ViewTreeObserver
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import expo.modules.kotlin.AppContext
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import expo.modules.kotlin.views.ExpoView

/** Tells the keyboard that the field inside holds a secret. */
class PhraseKeyboardModule : Module() {
  override fun definition() = ModuleDefinition {
    Name("WhitespacePhraseKeyboard")

    View(PhraseKeyboard::class) {}
  }
}

/**
 * Sets the field when it gets the focus, which is before the keyboard asks
 * what kind of field it is. So it holds however often React Native made the
 * field or set its type before. A later change of React Native starts from the
 * type that the field has, and keeps what is set here.
 */
class PhraseKeyboard(context: Context, appContext: AppContext) :
  ExpoView(context, appContext), ViewTreeObserver.OnGlobalFocusChangeListener {
  override fun onAttachedToWindow() {
    super.onAttachedToWindow()
    viewTreeObserver.addOnGlobalFocusChangeListener(this)
  }

  override fun onDetachedFromWindow() {
    viewTreeObserver.removeOnGlobalFocusChangeListener(this)
    super.onDetachedFromWindow()
  }

  override fun onGlobalFocusChanged(oldFocus: View?, newFocus: View?) {
    val field = newFocus as? EditText ?: return
    if (generateSequence(field.parent) { it.parent }.none { it === this }) return
    // A field that this fails on still takes the words.
    runCatching { holdsSecret(field) }
  }
}

private const val KIND = InputType.TYPE_MASK_CLASS or InputType.TYPE_MASK_VARIATION
private const val SHOWN_PASSWORD =
  InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD

private fun holdsSecret(field: EditText) {
  field.imeOptions = field.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
  val type = (field.inputType and KIND.inv()) or SHOWN_PASSWORD
  if (type == field.inputType) return
  val start = field.selectionStart
  val end = field.selectionEnd
  field.inputType = type
  // A new type moves the cursor to the start.
  if (start >= 0 && end >= 0) field.setSelection(start, end)
}
