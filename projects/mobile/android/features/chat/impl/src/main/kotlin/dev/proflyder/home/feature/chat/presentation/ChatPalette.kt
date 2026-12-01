package dev.proflyder.home.feature.chat.presentation

import dev.proflyder.home.core.model.ChatCommand
import dev.proflyder.home.core.model.ChatCommandOption
import java.time.ZoneId

internal enum class LocalCommand { NEW_CHAT, CHATS }

internal data class PaletteEntry(
    val key: String,
    val title: String,
    val detail: String,
    val text: String,
    val sendNow: Boolean,
    val nextRun: RunMoment? = null,
    val local: LocalCommand? = null,
)

internal object ChatPalette {
    const val PREFIX = '/'
    private const val ARGS_SEPARATOR = ' '
    private const val MAX_ENTRIES = 20
    private val LOCAL = mapOf("new" to LocalCommand.NEW_CHAT, "chats" to LocalCommand.CHATS)

    fun opens(draft: String): Boolean = draft.firstOrNull() == PREFIX && '\n' !in draft

    fun entries(draft: String, commands: List<ChatCommand>, now: Long = 0, zone: ZoneId = ZoneId.systemDefault()): List<PaletteEntry> {
        if (!opens(draft)) return emptyList()
        val body = draft.drop(1)
        val name = body.substringBefore(ARGS_SEPARATOR)
        val entries = when (ARGS_SEPARATOR in body) {
            true -> options(commands.firstOrNull { it.name == name }, body.substringAfter(ARGS_SEPARATOR).trim(), Clock(now, zone))
            false -> commands.filter { it.name.startsWith(name, ignoreCase = true) }.map(::commandEntry)
        }
        return entries.take(MAX_ENTRIES)
    }

    private fun commandEntry(command: ChatCommand): PaletteEntry = PaletteEntry(
        key = "c-${command.name}",
        title = listOfNotNull("$PREFIX${command.name}", command.args).joinToString(ARGS_SEPARATOR.toString()),
        detail = command.description,
        text = "$PREFIX${command.name}" + if (command.takesArgs) ARGS_SEPARATOR.toString() else "",
        sendNow = !command.takesArgs,
        local = LOCAL[command.name],
    )

    private fun options(command: ChatCommand?, query: String, clock: Clock): List<PaletteEntry> {
        command ?: return emptyList()
        return command.options.filter { it.matches(query) }.map { optionEntry(command, it, clock) }
    }

    private fun ChatCommandOption.matches(query: String): Boolean =
        value.startsWith(query, ignoreCase = true) || label.contains(query, ignoreCase = true)

    private fun optionEntry(command: ChatCommand, option: ChatCommandOption, clock: Clock): PaletteEntry {
        val text = "$PREFIX${command.name}$ARGS_SEPARATOR${option.value}"
        val next = option.nextRunMillis?.let { SessionHeaders.runMoment(it, clock.now, clock.zone) }
        return PaletteEntry("o-${command.name}-${option.value}", text, option.label, text, sendNow = true, next)
    }

    private class Clock(val now: Long, val zone: ZoneId)
}
