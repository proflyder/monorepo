package dev.proflyder.home.core.model

data class AssistantInstance(val id: String, val title: String)

data class AssistantDirectory(val defaultId: String, val instances: List<AssistantInstance>)

data class AssistantChoice(
    val instances: List<AssistantInstance> = emptyList(),
    val selectedId: String? = null,
    val defaultId: String? = null,
) {
    val switchable: Boolean get() = instances.size > 1

    fun isSelected(instance: AssistantInstance): Boolean = instance.id == selectedId
}

interface AssistantSelectionStore {
    suspend fun load(): String?

    suspend fun save(id: String)
}
