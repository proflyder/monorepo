package dev.proflyder.home.core.presentation

sealed interface PagingIntent {
    data object Refresh : PagingIntent

    data object LoadMore : PagingIntent

    data object Retry : PagingIntent
}

sealed interface ListItemIntent {
    data class Remove(val key: String) : ListItemIntent

    data object Undo : ListItemIntent
}
