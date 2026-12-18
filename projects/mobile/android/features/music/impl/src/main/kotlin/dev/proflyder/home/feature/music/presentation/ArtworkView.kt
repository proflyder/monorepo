package dev.proflyder.home.feature.music.presentation

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.widget.ImageView
import dev.proflyder.home.feature.music.Artwork

internal fun ImageView.showArtwork(artwork: Artwork?) {
    setImageBitmap(artwork?.let(::decodeArtwork))
}

internal fun decodeArtwork(artwork: Artwork): Bitmap? =
    runCatching { BitmapFactory.decodeByteArray(artwork.bytes, 0, artwork.bytes.size) }.getOrNull()
