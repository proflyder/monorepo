package dev.proflyder.home.core.network

import dev.proflyder.home.core.model.AssistantChoice
import dev.proflyder.home.core.model.AssistantDirectory
import dev.proflyder.home.core.model.AssistantInstance
import dev.proflyder.home.core.model.AssistantSelectionStore
import dev.proflyder.home.core.model.Outcome
import dev.zacsweers.metro.AppScope
import dev.zacsweers.metro.ContributesBinding
import dev.zacsweers.metro.Inject
import dev.zacsweers.metro.SingleIn
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.serialization.Serializable
import okhttp3.Call
import okhttp3.Interceptor
import okhttp3.Request
import okhttp3.Response
import retrofit2.http.GET

@Serializable
internal data class AssistantInstanceDto(val id: String = "", val title: String = "")

@Serializable
internal data class AssistantDirectoryDto(
    val default: String = "",
    val instances: List<AssistantInstanceDto> = emptyList(),
)

internal interface AssistantDirectoryApi {
    @Idempotent
    @GET("v1/instances")
    suspend fun directory(): Outcome<AssistantDirectoryDto>
}

internal fun AssistantDirectoryDto.toDomain(): AssistantDirectory = AssistantDirectory(
    defaultId = default,
    instances = instances.filter { it.id.isNotBlank() }.map { AssistantInstance(it.id, it.title.ifBlank { it.id }) },
)

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class HttpAssistantDirectoryClient(private val http: HomeHttp) : AssistantDirectoryClient {
    private val api: AssistantDirectoryApi by lazy { http.rest(AssistantDirectoryApi::class, Target.Control) }

    override suspend fun directory(): Outcome<AssistantDirectory> = api.directory().mapResult { it.toDomain() }
}

@SingleIn(AppScope::class)
@Inject
class SelectedAssistant {
    private val current = MutableStateFlow<String?>(null)

    val id: StateFlow<String?> = current.asStateFlow()

    internal fun set(id: String?) {
        current.value = id
    }
}

@SingleIn(AppScope::class)
@ContributesBinding(AppScope::class)
@Inject
class LiveAssistantSwitch(
    private val client: AssistantDirectoryClient,
    private val selected: SelectedAssistant,
    private val scope: CoroutineScope,
    private val store: AssistantSelectionStore,
) : AssistantSwitch {
    private val current = MutableStateFlow(AssistantChoice())

    override val choice: StateFlow<AssistantChoice> = current.asStateFlow()

    override fun refresh() {
        scope.launch {
            restoreSaved()
            (client.directory() as? Outcome.Success)?.value?.let(::apply)
        }
    }

    private suspend fun restoreSaved() {
        if (current.value.selectedId != null) return
        val saved = store.load() ?: return
        current.update { it.copy(selectedId = it.selectedId ?: saved) }
        selected.set(current.value.selectedId)
    }

    override fun select(id: String) {
        if (current.value.instances.none { it.id == id }) return
        if (current.value.selectedId == id) return
        selected.set(id)
        current.update { it.copy(selectedId = id) }
        scope.launch { store.save(id) }
    }

    private fun apply(directory: AssistantDirectory) {
        val kept = current.value.selectedId?.takeIf { id -> directory.instances.any { it.id == id } }
        val chosen = kept ?: directory.defaultId
        current.value = AssistantChoice(directory.instances, chosen, directory.defaultId)
        selected.set(chosen)
    }
}

internal fun Request.forInstance(id: String?): Request =
    id?.let { newBuilder().header(AssistantInstanceInterceptor.HEADER, it).build() } ?: this

internal fun Call.Factory.forInstance(id: String?): Call.Factory =
    if (id == null) this else Call.Factory { request -> newCall(request.forInstance(id)) }

internal class AssistantInstanceInterceptor(private val selected: () -> String?) : Interceptor {
    override fun intercept(chain: Interceptor.Chain): Response {
        val request = chain.request()
        if (request.header(HEADER) != null || !request.url.encodedPath.isAssistantPath()) return chain.proceed(request)
        return chain.proceed(request.forInstance(selected()))
    }

    private fun String.isAssistantPath(): Boolean = ASSISTANT_PATHS.any(::startsWith)

    companion object {
        const val HEADER = "X-Assistant-Instance"
        private val ASSISTANT_PATHS = listOf("/v1/chat/", "/v1/assistant/")
    }
}
