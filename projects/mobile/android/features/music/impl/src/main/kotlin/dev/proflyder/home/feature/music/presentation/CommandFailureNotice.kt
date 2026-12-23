package dev.proflyder.home.feature.music.presentation

import android.view.View
import dev.proflyder.home.core.model.RemoteFailure
import dev.proflyder.home.core.ui.NoticeKind
import dev.proflyder.home.core.ui.Notices
import dev.proflyder.home.core.ui.userMessage

internal fun View.showCommandFailure(failure: RemoteFailure) {
    Notices.show(this, failure.userMessage(context), NoticeKind.Error, long = true)
}
