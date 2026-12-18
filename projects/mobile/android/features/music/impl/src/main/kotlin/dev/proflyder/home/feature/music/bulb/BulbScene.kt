package dev.proflyder.home.feature.music.bulb

internal data class BulbScene(
    val playing: Boolean = false,
    val loudness: Float = 0f,
    val trackKey: String = "",
    val artwork: ArtworkPixels? = null,
)

internal class ArtworkPixels(val version: String, val side: Int, val argb: IntArray) {
    init {
        require(argb.size == side * side)
    }

    override fun equals(other: Any?): Boolean = other is ArtworkPixels && other.version == version

    override fun hashCode(): Int = version.hashCode()

    override fun toString(): String = "ArtworkPixels($version, $side)"
}
