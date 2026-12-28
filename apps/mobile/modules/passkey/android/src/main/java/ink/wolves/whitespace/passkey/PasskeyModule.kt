package ink.wolves.whitespace.passkey

import android.os.Build
import android.util.Base64
import androidx.credentials.CreatePublicKeyCredentialRequest
import androidx.credentials.CreatePublicKeyCredentialResponse
import androidx.credentials.CredentialManager
import androidx.credentials.GetCredentialRequest
import androidx.credentials.GetPublicKeyCredentialOption
import androidx.credentials.PublicKeyCredential
import androidx.credentials.exceptions.CreateCredentialCancellationException
import androidx.credentials.exceptions.CreateCredentialException
import androidx.credentials.exceptions.CreateCredentialNoCreateOptionException
import androidx.credentials.exceptions.CreateCredentialProviderConfigurationException
import androidx.credentials.exceptions.CreateCredentialUnsupportedException
import androidx.credentials.exceptions.GetCredentialCancellationException
import androidx.credentials.exceptions.GetCredentialException
import androidx.credentials.exceptions.GetCredentialProviderConfigurationException
import androidx.credentials.exceptions.GetCredentialUnsupportedException
import androidx.credentials.exceptions.NoCredentialException
import androidx.credentials.exceptions.domerrors.DomError
import androidx.credentials.exceptions.domerrors.InvalidStateError
import androidx.credentials.exceptions.domerrors.NotAllowedError
import androidx.credentials.exceptions.publickeycredential.CreatePublicKeyCredentialDomException
import androidx.credentials.exceptions.publickeycredential.GetPublicKeyCredentialDomException
import com.google.android.gms.common.internal.RootTelemetryConfigManager
import com.google.android.gms.common.internal.RootTelemetryConfiguration
import expo.modules.kotlin.functions.Coroutine
import expo.modules.kotlin.modules.Module
import expo.modules.kotlin.modules.ModuleDefinition
import java.security.SecureRandom
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

/**
 * Passkeys as a source of one secret each, by the PRF extension. It answers
 * `nativePasskeys` of packages/crypto/src/passkey.ts, which says what each
 * reason means. Android takes and gives the JSON of WebAuthn.
 */
class PasskeyModule : Module() {
  /**
   * The request whose sheet is open. Only the queue of the modules reads and
   * writes it, on which every request starts too: so a `close` that follows a
   * request finds it, also before its sheet shows.
   */
  private var open: Job? = null

  override fun definition() = ModuleDefinition {
    Name("WhitespacePasskey")

    AsyncFunction("create") Coroutine {
      host: String, account: ByteArray, name: String, existing: List<ByteArray>, input: ByteArray ->
      if (tooOld) return@Coroutine reason("unsupported")
      val options = JSONObject()
        .put("rp", JSONObject().put("id", host).put("name", "Whitespace"))
        .put("user", JSONObject().put("id", text(account)).put("name", name).put("displayName", name))
        .put("challenge", challenge())
        // Any will do, since nobody checks a signature: ES256, EdDSA, RS256.
        .put("pubKeyCredParams", JSONArray(listOf(-7, -8, -257).map {
          JSONObject().put("type", "public-key").put("alg", it)
        }))
        .put("authenticatorSelection", JSONObject()
          .put("residentKey", "required")
          .put("requireResidentKey", true)
          .put("userVerification", "required"))
        .put("excludeCredentials", described(existing))
        .put("extensions", prf(input))
      try {
        val made = shown {
          manager().createCredential(
            appContext.throwingActivity, CreatePublicKeyCredentialRequest(options.toString()))
        } ?: return@Coroutine reason("dismissed")
        answer((made as CreatePublicKeyCredentialResponse).registrationResponseJson)
      } catch (error: CreateCredentialException) {
        reason(reasonOf(error))
      }
    }

    AsyncFunction("open") Coroutine { host: String, ids: List<ByteArray>, input: ByteArray ->
      if (tooOld) return@Coroutine reason("unsupported")
      val options = JSONObject()
        .put("rpId", host)
        .put("challenge", challenge())
        .put("userVerification", "required")
        .put("allowCredentials", described(ids))
        .put("extensions", prf(input))
      try {
        val used = shown {
          manager().getCredential(
            appContext.throwingActivity,
            GetCredentialRequest(listOf(GetPublicKeyCredentialOption(options.toString()))))
        } ?: return@Coroutine reason("dismissed")
        answer((used.credential as PublicKeyCredential).authenticationResponseJson)
      } catch (error: GetCredentialException) {
        reason(reasonOf(error))
      }
    }

    Function("close") {
      appContext.modulesQueue.launch { open?.cancel() }
      Unit
    }
  }

  /**
   * What the person answers on the system's sheet, or `null` once `close` was
   * called. Android then takes the sheet away, also the bar that it shows at
   * the bottom of the screen to somebody without a passkey. A request that is
   * still open ends first, since nothing could close it any more.
   */
  private suspend fun <T : Any> shown(ask: suspend () -> T): T? = coroutineScope {
    val sheet = async(Dispatchers.Main) { ask() }
    open?.cancel()
    open = sheet
    try {
      sheet.await()
    } catch (closed: CancellationException) {
      // The module itself can end too, and then nobody waits.
      ensureActive()
      null
    } finally {
      if (open === sheet) open = null
    }
  }

  /** Google has passkeys from Android 9. */
  private val tooOld = Build.VERSION.SDK_INT < Build.VERSION_CODES.P

  private fun manager(): CredentialManager {
    reportNothing()
    return CredentialManager.create(appContext.throwingActivity)
  }
}

/**
 * Google's libraries note which of their calls an app makes, how long each
 * takes and how it ends, and hand that to Google Play services, if the
 * configuration says so that Play services sends along as a call connects.
 * They take none with a lower version than they have, and this has the highest.
 * An empty one puts it back to nothing at all, so this runs before each use.
 */
private fun reportNothing() = RootTelemetryConfigManager.getInstance()
  .zza(RootTelemetryConfiguration(Int.MAX_VALUE, false, false, 0, 0))

private fun reason(name: String): Map<String, Any?> = mapOf("reason" to name)

private fun reasonOf(error: CreateCredentialException) = when (error) {
  is CreateCredentialCancellationException -> "dismissed"
  is CreatePublicKeyCredentialDomException -> reasonOf(error.domError)
  is CreateCredentialNoCreateOptionException,
  is CreateCredentialProviderConfigurationException,
  is CreateCredentialUnsupportedException -> "unsupported"
  else -> "failed"
}

private fun reasonOf(error: GetCredentialException) = when (error) {
  is GetCredentialCancellationException, is NoCredentialException -> "dismissed"
  is GetPublicKeyCredentialDomException -> reasonOf(error.domError)
  is GetCredentialProviderConfigurationException,
  is GetCredentialUnsupportedException -> "unsupported"
  else -> "failed"
}

private fun reasonOf(error: DomError) = when (error) {
  is NotAllowedError -> "dismissed"
  is InvalidStateError -> "already_there"
  else -> "failed"
}

private fun answer(json: String): Map<String, Any?> {
  val credential = JSONObject(json)
  val prf = credential.optJSONObject("clientExtensionResults")?.optJSONObject("prf")
  return mapOf(
    "id" to bytes(credential.getString("rawId")),
    "account" to credential.getJSONObject("response").text("userHandle")?.let(::bytes),
    "secret" to prf?.optJSONObject("results")?.text("first")?.let(::bytes),
  )
}

private fun JSONObject.text(name: String) = if (isNull(name)) null else getString(name)

private fun prf(input: ByteArray) =
  JSONObject().put("prf", JSONObject().put("eval", JSONObject().put("first", text(input))))

private fun described(ids: List<ByteArray>) =
  JSONArray(ids.map { JSONObject().put("type", "public-key").put("id", text(it)) })

/** Nobody checks the signature, so the challenge is thrown away. */
private fun challenge() = text(ByteArray(32).also { SecureRandom().nextBytes(it) })

private const val BASE64URL = Base64.URL_SAFE or Base64.NO_PADDING or Base64.NO_WRAP

private fun text(bytes: ByteArray): String = Base64.encodeToString(bytes, BASE64URL)

private fun bytes(text: String): ByteArray = Base64.decode(text, BASE64URL)
