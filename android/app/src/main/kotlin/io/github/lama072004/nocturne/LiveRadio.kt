package io.github.lama072004.nocturne

import android.content.Context
import android.os.Bundle
import androidx.annotation.OptIn
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.util.UnstableApi
import androidx.media3.exoplayer.drm.DrmSessionManagerProvider
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.exoplayer.source.MediaSource
import androidx.media3.exoplayer.upstream.LoadErrorHandlingPolicy

/**
 * Alles, was einen Radiosender (Live-Stream) von einem Titel unterscheidet
 * (Roadmap Punkt 2b).
 *
 * Erkannt wird ein Sender an seiner Media-ID `station:<id>`. Er steht immer
 * ALLEIN in der Liste des Players; die Warteschlange der Musik bleibt in Rust
 * unverändert liegen. Für Sender gilt: kein Spulen, keine Länge, kein Download,
 * kein Cache, kein Crossfade, kein Scrobbling, kein Autoplay, kein Speichern
 * der Warteschlange – nur die eigene Hörzeit ([RadioClock]).
 */
object LiveRadio {
    /** Vertrag mit Rust (`api::stations::MEDIA_PREFIX`) und Dart. */
    const val PREFIX = "station:"

    /** Extras im MediaItem: Sender-ID für das Auflösen der Adresse. */
    const val EXTRA_STATION_ID = "stationId"

    /** Extras in den Metadaten (auch für die Oberfläche lesbar). */
    const val EXTRA_STATION_NAME = "stationName"
    const val EXTRA_STREAM_TITLE = "streamTitle"

    fun isStation(item: MediaItem?): Boolean = item?.mediaId?.startsWith(PREFIX) == true

    /** Sender-ID oder `null`, wenn es kein Sender ist. */
    fun stationId(item: MediaItem?): String? =
        item?.mediaId?.takeIf { it.startsWith(PREFIX) }?.removePrefix(PREFIX)

    fun stationName(item: MediaItem?): String =
        item?.mediaMetadata?.extras?.getString(EXTRA_STATION_NAME).orEmpty()

    fun streamTitle(item: MediaItem?): String? =
        item?.mediaMetadata?.extras?.getString(EXTRA_STREAM_TITLE)

    /**
     * Anzeige eines Senders: Schickt der Stream einen Titel mit (ICY), steht
     * er oben und der Sendername darunter, sonst nur der Sendername. Das gilt
     * so auch für Benachrichtigung, Sperrbildschirm, Auto und Widgets.
     */
    fun metadata(name: String, streamTitle: String?): MediaMetadata =
        MediaMetadata.Builder()
            .setTitle(streamTitle ?: name)
            .setArtist(if (streamTitle != null) name else null)
            .setIsPlayable(true)
            .setIsBrowsable(false)
            .setMediaType(MediaMetadata.MEDIA_TYPE_RADIO_STATION)
            .setExtras(Bundle().apply {
                putString(EXTRA_STATION_NAME, name)
                putString(EXTRA_STREAM_TITLE, streamTitle)
            })
            .build()

    /**
     * Sender-Eintrag ohne Adresse (die baut erst der Dienst, siehe
     * PlaybackService.resolve – Stream-Adressen können Zugangsdaten enthalten
     * und sollen nicht durch die Session reisen).
     */
    fun item(stationId: String, name: String): MediaItem =
        MediaItem.Builder()
            .setMediaId(PREFIX + stationId)
            .setRequestMetadata(
                MediaItem.RequestMetadata.Builder()
                    .setExtras(Bundle().apply {
                        // Leere Song-ID = "Eintrag der eigenen App"
                        // (PlaybackService.isOwnItem).
                        putString(PlaybackService.EXTRA_SONG_ID, "")
                        putString(EXTRA_STATION_ID, stationId)
                        putString(EXTRA_STATION_NAME, name)
                    })
                    .build(),
            )
            .setMediaMetadata(metadata(name, null))
            .build()
}

/**
 * Wählt je Eintrag den Weg zu den Daten: Titel über die Caches, Sender direkt
 * aus dem Netz.
 *
 * WARUM zwei Fabriken? Ein Live-Stream ist endlos. Im Streaming-Cache würde er
 * nur die gespeicherten Titel verdrängen und beim nächsten Mal Altes abspielen.
 */
@OptIn(UnstableApi::class)
class LiveAwareMediaSourceFactory(context: Context) : MediaSource.Factory {
    private val music = DefaultMediaSourceFactory(context)
        .setDataSourceFactory(MediaCache.playbackDataSourceFactory(context))
    private val live = DefaultMediaSourceFactory(context)
        .setDataSourceFactory(MediaCache.liveDataSourceFactory())

    override fun createMediaSource(mediaItem: MediaItem): MediaSource =
        (if (LiveRadio.isStation(mediaItem)) live else music).createMediaSource(mediaItem)

    override fun getSupportedTypes(): IntArray = music.supportedTypes

    override fun setDrmSessionManagerProvider(provider: DrmSessionManagerProvider): MediaSource.Factory {
        music.setDrmSessionManagerProvider(provider)
        live.setDrmSessionManagerProvider(provider)
        return this
    }

    override fun setLoadErrorHandlingPolicy(policy: LoadErrorHandlingPolicy): MediaSource.Factory {
        music.setLoadErrorHandlingPolicy(policy)
        live.setLoadErrorHandlingPolicy(policy)
        return this
    }
}
