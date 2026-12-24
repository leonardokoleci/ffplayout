<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, shallowRef, watch } from 'vue'
import type { HlsJsVideoElement, HlsSource } from '@videojs/html/media/hlsjs-video'
import { Hls } from '@videojs/hlsjs-video'
import { previewLog, previewNumber, previewStateLog } from '@/composables/previewDebug'
import { readPreviewState, savePreviewState } from '@/composables/previewPersist'
import PreviewShell from '@/components/utils/PreviewShell.vue'
import '@videojs/html/video/player'
import '@videojs/html/video/neutral-skin'
import '@videojs/html/live-video/player'
import '@videojs/html/live-video/neutral-skin'
import '@videojs/html/media/hlsjs-video'

// Keep Vue's self-component resolution distinct from the <video-player> element.
defineOptions({ name: 'VideoPlayback' })

const props = withDefaults(defineProps<{ src: string; type?: string; live?: boolean }>(), { live: false })
const emit = defineEmits<{ latency: [milliseconds: number | null] }>()
const media = shallowRef<HTMLVideoElement | HlsJsVideoElement>()
const shellPaused = shallowRef(true)
const shellMuted = shallowRef(false)
const shellVolume = shallowRef(1)
const generation = shallowRef(0)
const hls = computed(() => /mpegurl/i.test(props.type ?? '') || /\.m3u8(?:[?#]|$)/i.test(props.src))

// hls.js otherwise starts three segments behind the live edge, so an operator
// jump stays hidden until that stale buffer drains. Keep the preview next to
// the edge and catch up quickly when it drifts.
const liveEngine = {
    liveSyncDurationCount: 1,
    liveMaxLatencyDurationCount: 2,
    maxLiveSyncPlaybackRate: 2,
} satisfies NonNullable<NonNullable<HlsSource['engine']>['hlsJs']>
const hlsSource = computed<HlsSource>(() => ({
    src: props.src,
    type: props.type,
    // The live-edge tuning is for the playout restream only; VOD playlists
    // (e.g. recorded m3u8 files) need the default config so duration/seek work.
    engine: props.live ? { hlsJs: liveEngine } : undefined,
}))
let retry: ReturnType<typeof setTimeout> | undefined
let disposed = false
let attachedEngine: NonNullable<HlsJsVideoElement['engine']> | null = null
let detachPreview: (() => void) | undefined

type PreviewMedia = HTMLMediaElement | HlsJsVideoElement

function previewElement(value: PreviewMedia | undefined) {
    return value && 'engine' in value ? value : undefined
}

function previewRanges(ranges: TimeRanges) {
    return Array.from({ length: ranges.length }, (_, index) => ({
        start: previewNumber(ranges.start(index)),
        end: previewNumber(ranges.end(index)),
    }))
}

function previewState(element: PreviewMedia) {
    const hlsElement = previewElement(element)
    const engine = hlsElement?.engine ?? null
    const seekable = previewRanges(element.seekable)
    const seekableEnd = seekable.at(-1)?.end ?? null

    return {
        currentTime: previewNumber(element.currentTime),
        paused: element.paused,
        readyState: element.readyState,
        seekable,
        buffered: previewRanges(element.buffered),
        edgeGap: seekableEnd == null ? null : previewNumber(seekableEnd - element.currentTime),
        latency: engine ? previewNumber(engine.latency) : null,
        targetLatency: engine?.targetLatency == null ? null : previewNumber(engine.targetLatency),
        maxLatency: engine ? previewNumber(engine.maxLatency) : null,
        liveSyncPosition: engine?.liveSyncPosition == null ? null : previewNumber(engine.liveSyncPosition),
        liveEdgeStart: hlsElement ? previewNumber(hlsElement.liveEdgeStart) : null,
        targetLiveWindow: hlsElement ? previewNumber(hlsElement.targetLiveWindow) : null,
        streamType: hlsElement?.streamType ?? null,
    }
}

function attachEngineDiagnostics(engine: NonNullable<HlsJsVideoElement['engine']>) {
    previewLog('hls-engine', { version: Hls.version })

    engine.on(Hls.Events.MANIFEST_PARSED, (_event, data) => {
        previewLog('hls-manifest', { levels: data.levels.length })
    })

    engine.on(Hls.Events.LEVEL_LOADED, (_event, data) => {
        const { details } = data
        const last = details.fragments.at(-1)
        const media = engine.media

        previewLog('hls-playlist', {
            level: data.level,
            live: details.live,
            targetDuration: details.targetduration,
            totalDuration: previewNumber(details.totalduration),
            startSN: details.startSN,
            endSN: details.endSN,
            edge: previewNumber(details.edge),
            fragments: details.fragments.length,
            lastStart: last ? previewNumber(last.start) : null,
            lastEnd: last ? previewNumber(last.start + last.duration) : null,
            lastPdt: last?.rawProgramDateTime ?? null,
            ...(media ? previewState(media) : {}),
        })
    })

    engine.on(Hls.Events.FRAG_LOADED, (_event, data) => {
        const stats = (data as { stats?: { loading: { start: number; end: number } } }).stats
        const loadingMs = stats ? previewNumber(stats.loading.end - stats.loading.start) : null

        previewLog('hls-frag-loaded', {
            sn: data.frag.sn,
            start: previewNumber(data.frag.start),
            end: previewNumber(data.frag.start + data.frag.duration),
            duration: previewNumber(data.frag.duration),
            url: data.frag.relurl,
            pdt: data.frag.rawProgramDateTime,
            loadingMs,
        })
    })

    engine.on(Hls.Events.FRAG_CHANGED, (_event, data) => {
        const media = engine.media

        previewLog('hls-frag-changed', {
            sn: data.frag.sn,
            start: previewNumber(data.frag.start),
            end: previewNumber(data.frag.start + data.frag.duration),
            duration: previewNumber(data.frag.duration),
            url: data.frag.relurl,
            pdt: data.frag.rawProgramDateTime,
            ...(media ? previewState(media) : {}),
        })
    })

    engine.on(Hls.Events.ERROR, (_event, data) => {
        previewLog('hls-error', {
            type: data.type,
            details: data.details,
            fatal: data.fatal,
            reason: data.reason,
            error: data.error?.message ?? null,
        })
    })
}

function attachPreviewDiagnostics(element: PreviewMedia | undefined) {
    detachPreview?.()
    detachPreview = undefined
    attachedEngine = null
    if (!element || !props.live || !hls.value) return

    previewLog('media-mounted', {
        src: props.src,
        type: props.type ?? null,
        live: props.live,
        ...previewState(element),
    })

    const domEvents = [
        'loadedmetadata',
        'canplay',
        'playing',
        'waiting',
        'stalled',
        'seeking',
        'seeked',
        'pause',
    ] as const
    const listeners = domEvents.map((name) => {
        const handler = () => previewLog(`media-${name}`, previewState(element))
        element.addEventListener(name, handler)

        return [name, handler] as const
    })

    const syncEngine = () => {
        const engine = previewElement(element)?.engine ?? null
        if (!engine || engine === attachedEngine) return
        attachedEngine = engine
        attachEngineDiagnostics(engine)
    }

    syncEngine()
    const enginePoll = setInterval(syncEngine, 500)
    const snapshot = setInterval(() => previewLog('snapshot', previewState(element)), 1000)
    const latencyPoll = setInterval(() => {
        const engine = previewElement(element)?.engine
        const latency = engine && !element.paused ? Math.max(0, engine.latency) * 1000 : 0
        emit('latency', Number.isFinite(latency) ? latency : 0)
    }, 250)

    detachPreview = () => {
        clearInterval(enginePoll)
        clearInterval(snapshot)
        clearInterval(latencyPoll)
        emit('latency', 0)
        for (const [name, handler] of listeners) element.removeEventListener(name, handler)
    }
}

interface IntendedState {
    volume: number
    muted: boolean
    paused: boolean
}

interface PreviewPlayerStore {
    paused?: boolean
    muted?: boolean
    volume?: number
    setVolume(volume: number): number
    setMuted(muted: boolean): boolean
    play(): Promise<void> | void
    pause(): void
}

function previewPlayerStore(element: PreviewMedia): PreviewPlayerStore | undefined {
    const root = element instanceof Element ? element.closest('live-video-player, video-player') : null
    return (root as unknown as { store?: PreviewPlayerStore } | null)?.store
}

let stateRestored = false
let applyingState = false
let lastUserGestureAt = Number.NEGATIVE_INFINITY
let intendedState: IntendedState | null = null
let enforceTimer: ReturnType<typeof setInterval> | undefined
let clearAutoResume: ((event: Event) => void) | undefined
let autoplayMuted = false
let volumeEventBlocker: ((event: Event) => void) | undefined
let autoplayRetry: ReturnType<typeof setTimeout> | undefined
let autoplayAttempts = 0
let detachRestoreDiagnostics: (() => void) | undefined
const restoredElements = new WeakSet<PreviewMedia>()

function markUserGesture() {
    lastUserGestureAt = performance.now()
}

function fromUserGesture() {
    return performance.now() - lastUserGestureAt < 3000
}

function previewPlayLog(event: string, element: PreviewMedia, extra: Record<string, unknown> = {}) {
    const store = previewPlayerStore(element)
    const networkState = 'networkState' in element ? element.networkState : null
    previewStateLog(
        `${event} P=${element.paused} M=${element.muted} V=${element.volume} RS=${element.readyState} NS=${networkState} hasSrc=${Boolean(element.currentSrc || ('src' in element ? element.src : ''))} storeP=${store?.paused ?? null} storeM=${store?.muted ?? null} storeV=${store?.volume ?? null} autoMute=${autoplayMuted} attempt=${autoplayAttempts}`,
        extra,
    )
}

function stopAutoplayRetry() {
    clearTimeout(autoplayRetry)
    autoplayRetry = undefined
}

function startPreviewPlayback(element: PreviewMedia) {
    stopAutoplayRetry()
    autoplayAttempts = 0
    const attempt = () => {
        if (disposed || media.value !== element || intendedState?.paused) return
        autoplayAttempts++
        previewPlayLog('video-play-attempt', element)
        const store = previewPlayerStore(element)
        const start = () => (store ? store.play() : element.play())
        try {
            void Promise.resolve(start())
                .then(() => previewPlayLog('video-play-resolved', element))
                .catch((error: unknown) => {
                    previewPlayLog('video-play-rejected', element, {
                        errorName: error instanceof Error ? error.name : String(error),
                        errorMessage: error instanceof Error ? error.message : null,
                    })
                    if (autoplayAttempts < 12 && !disposed && media.value === element && !intendedState?.paused) {
                        autoplayRetry = setTimeout(attempt, 250)
                    }
                })
        } catch (error: unknown) {
            previewPlayLog('video-play-rejected', element, {
                errorName: error instanceof Error ? error.name : String(error),
                errorMessage: error instanceof Error ? error.message : null,
            })
            if (autoplayAttempts < 12 && !disposed && media.value === element && !intendedState?.paused) {
                autoplayRetry = setTimeout(attempt, 250)
            }
        }
    }
    attempt()
}

function attachRestoreDiagnostics(element: PreviewMedia) {
    detachRestoreDiagnostics?.()
    const names = [
        'loadstart',
        'loadedmetadata',
        'canplay',
        'play',
        'playing',
        'pause',
        'waiting',
        'error',
        'emptied',
        'volumechange',
    ] as const
    const listeners = names.map((name) => {
        const handler = (event: Event) => previewPlayLog(`video-event-${name}`, element, { eventTrusted: event.isTrusted })
        element.addEventListener(name, handler, true)

        return [name, handler] as const
    })
    detachRestoreDiagnostics = () => {
        for (const [name, handler] of listeners) element.removeEventListener(name, handler, true)
        detachRestoreDiagnostics = undefined
    }
}

function applyStoredState(element: PreviewMedia, state: IntendedState) {
    applyingState = true
    // The player store may not have attached its media target yet when the
    // preview mounts (StoreError: NO_TARGET), so fall back to setting the
    // element directly — the store follows element volume/mute changes.
    const setDirectly = () => {
        if (element.volume !== state.volume) element.volume = state.volume
        if (element.muted !== state.muted) element.muted = state.muted
    }
    try {
        const store = previewPlayerStore(element)
        if (store) {
            store.setVolume(state.volume)
            store.setMuted(state.muted)
        } else {
            setDirectly()
        }
        if (state.paused && !element.paused) {
            if (store) store.pause()
            else element.pause()
        }
    } catch {
        setDirectly()
        if (state.paused && !element.paused) element.pause()
    }
    queueMicrotask(() => {
        applyingState = false
    })
}

function blockVolumeEvents(element: PreviewMedia) {
    unblockVolumeEvents(element)
    volumeEventBlocker = (event: Event) => {
        if (autoplayMuted) event.stopImmediatePropagation()
    }
    element.addEventListener('volumechange', volumeEventBlocker, true)
}

function unblockVolumeEvents(element: PreviewMedia | undefined) {
    if (!volumeEventBlocker) return
    element?.removeEventListener('volumechange', volumeEventBlocker, true)
    volumeEventBlocker = undefined
}

function stopAutoResume() {
    if (!clearAutoResume) return
    window.removeEventListener('pointerdown', clearAutoResume, true)
    window.removeEventListener('pointerup', clearAutoResume, true)
    window.removeEventListener('keydown', clearAutoResume, true)
    window.removeEventListener('wheel', clearAutoResume, true)
    clearAutoResume = undefined
}

function resumeOnGesture(element: PreviewMedia) {
    stopAutoResume()
    if (import.meta.env.DEV) previewStateLog('video-autoplay-muted P=0 storedMuted=false')
    const resume = (event: Event) => {
        if (import.meta.env.DEV) {
            previewPlayLog(`video-gesture-${event.type}`, element, {
                target: event.target instanceof Element ? event.target.tagName : null,
            })
        }
        stopAutoResume()
        if (disposed || media.value !== element || !intendedState || intendedState.paused) return
        if (autoplayMuted) {
            unblockVolumeEvents(element)
            autoplayMuted = false
            element.muted = false
            if (import.meta.env.DEV) previewPlayLog('video-autoplay-unmute', element)
        }
    }
    clearAutoResume = resume
    window.addEventListener('pointerdown', resume, true)
    window.addEventListener('pointerup', resume, true)
    window.addEventListener('keydown', resume, true)
    window.addEventListener('wheel', resume, true)
}

function enforceStoredState(element: PreviewMedia) {
    if (disposed || media.value !== element || !intendedState) return
    const before = { volume: element.volume, muted: element.muted, paused: element.paused }
    if (autoplayMuted) {
        applyingState = true
        if (element.volume !== intendedState.volume) element.volume = intendedState.volume
        if (!element.muted) element.muted = true
        queueMicrotask(() => {
            applyingState = false
        })
    } else {
        applyStoredState(element, intendedState)
    }
    if (before.volume === element.volume && before.muted === element.muted && before.paused === element.paused) return
    if (import.meta.env.DEV) {
        previewStateLog(
            `video-enforce before V=${before.volume} M=${before.muted} P=${before.paused} after V=${element.volume} M=${element.muted} P=${element.paused}`,
            {
                before,
                after: { volume: element.volume, muted: element.muted, paused: element.paused },
            },
        )
    }
}

function restorePlaybackState() {
    const element = media.value
    if (!element || restoredElements.has(element)) return
    restoredElements.add(element)
    const stored = readPreviewState()
    const intended: IntendedState = {
        volume: stored.volume ?? element.volume,
        muted: stored.muted ?? element.muted,
        paused: stored.paused ?? false,
    }
    intendedState = intended
    stateRestored = true
    shellPaused.value = intended.paused
    shellMuted.value = intended.muted
    shellVolume.value = intended.volume
    attachRestoreDiagnostics(element)
    applyStoredState(element, intended)
    if (import.meta.env.DEV) {
        previewStateLog(
            `video-restore stored V=${stored.volume} M=${stored.muted} P=${stored.paused} applied V=${element.volume} M=${element.muted} P=${element.paused} store=${String(Boolean(previewPlayerStore(element)))}`,
            { source: 'video', stored, intended },
        )
        previewPlayLog('video-restore-state', element)
    }
    if (!intended.paused) {
        if (!intended.muted) {
            autoplayMuted = true
            blockVolumeEvents(element)
            element.muted = true
            if (import.meta.env.DEV) previewPlayLog('video-autoplay-mute', element)
            resumeOnGesture(element)
        }
        startPreviewPlayback(element)
    } else {
        stopAutoplayRetry()
    }
    savePreviewState(intended)
    clearInterval(enforceTimer)
    enforceTimer = setInterval(() => enforceStoredState(element), 100)
}

function persistVolume(event?: Event) {
    if (!stateRestored || disposed || !media.value) return
    if (!autoplayMuted) {
        shellVolume.value = media.value.volume
        shellMuted.value = media.value.muted
    }
    if (applyingState || autoplayMuted) return
    if (import.meta.env.DEV) {
        previewStateLog(
            `video-volumechange trusted=${String(event?.isTrusted ?? null)} V=${media.value.volume} M=${media.value.muted} gesture=${String(fromUserGesture())}`,
            { trusted: event?.isTrusted ?? null, gesture: fromUserGesture() },
        )
    }
    if (!fromUserGesture()) return
    if (intendedState) {
        intendedState.volume = media.value.volume
        intendedState.muted = media.value.muted
    }
    savePreviewState({ volume: media.value.volume, muted: media.value.muted })
}

function persistPaused(event?: Event) {
    if (!stateRestored || disposed || !media.value) return
    shellPaused.value = media.value.paused
    if (applyingState) return
    if (import.meta.env.DEV) {
        previewStateLog(
            `video-playback-change trusted=${String(event?.isTrusted ?? null)} P=${media.value.paused} gesture=${String(fromUserGesture())}`,
            { trusted: event?.isTrusted ?? null, gesture: fromUserGesture() },
        )
    }
    if (!media.value.paused && !autoplayMuted) stopAutoResume()
    if (!fromUserGesture()) return
    if (intendedState) intendedState.paused = media.value.paused
    savePreviewState({ paused: media.value.paused })
}

function togglePause() {
    const element = media.value
    if (!element) return
    if (!intendedState) {
        intendedState = { volume: element.volume, muted: element.muted, paused: true }
    }
    const store = previewPlayerStore(element)
    if (element.paused) {
        intendedState.paused = false
        shellPaused.value = false
        void Promise.resolve(store ? store.play() : element.play()).catch(() => {})
    } else {
        intendedState.paused = true
        shellPaused.value = true
        if (store) store.pause()
        else element.pause()
    }
    savePreviewState({ paused: intendedState.paused })
}

function toggleMute() {
    const element = media.value
    if (!element || !intendedState) return
    const muted = !shellMuted.value
    if (!muted && autoplayMuted) {
        unblockVolumeEvents(element)
        autoplayMuted = false
    }
    intendedState.muted = muted
    const store = previewPlayerStore(element)
    if (store) store.setMuted(muted)
    else element.muted = muted
}

function setVolume(volume: number) {
    const element = media.value
    if (!element || !intendedState) return
    shellVolume.value = volume
    if (volume > 0 && element.muted) {
        if (autoplayMuted) {
            unblockVolumeEvents(element)
            autoplayMuted = false
        }
        element.muted = false
        intendedState.muted = false
    }
    const store = previewPlayerStore(element)
    if (store) store.setVolume(volume)
    else element.volume = volume
}

function retryStream() {
    if (!props.live || retry !== undefined) return
    retry = setTimeout(() => {
        retry = undefined
        if (!disposed) generation.value++
    }, 2000)
}

watch(
    media,
    (element) => {
        restorePlaybackState()
        attachPreviewDiagnostics(element)
    },
    { flush: 'post' },
)
watch(
    () => props.src,
    () => {
        clearTimeout(retry)
        retry = undefined
    },
)

onMounted(() => {
    lastUserGestureAt = Number.NEGATIVE_INFINITY
    window.addEventListener('pointerdown', markUserGesture, true)
    window.addEventListener('pointerup', markUserGesture, true)
    window.addEventListener('keydown', markUserGesture, true)
    window.addEventListener('keyup', markUserGesture, true)
    window.addEventListener('wheel', markUserGesture, true)
    restorePlaybackState()
})

onBeforeUnmount(() => {
    disposed = true
    window.removeEventListener('pointerdown', markUserGesture, true)
    window.removeEventListener('pointerup', markUserGesture, true)
    window.removeEventListener('keydown', markUserGesture, true)
    window.removeEventListener('keyup', markUserGesture, true)
    window.removeEventListener('wheel', markUserGesture, true)
    detachPreview?.()
    detachPreview = undefined
    clearTimeout(retry)
    stopAutoplayRetry()
    clearInterval(enforceTimer)
    enforceTimer = undefined
    detachRestoreDiagnostics?.()
    stopAutoResume()
    unblockVolumeEvents(media.value)
    autoplayMuted = false
    stateRestored = false
    media.value?.pause()
    if (media.value instanceof HTMLVideoElement) {
        media.value.removeAttribute('src')
        media.value.load()
    }
})
</script>
<template>
    <!-- Live/stream preview: keep the stream-oriented overlay shell. -->
    <PreviewShell
        v-if="live"
        :paused="shellPaused"
        :muted="shellMuted"
        :volume="shellVolume"
        @toggle-pause="togglePause"
        @toggle-mute="toggleMute"
        @volume="setVolume"
    >
        <component :is="'live-video-player'" class="block w-full">
            <hlsjs-video
                v-if="hls"
                :key="`${src}:${generation}`"
                ref="media"
                class="block aspect-video w-full"
                :source="hlsSource"
                preload="auto"
                playsinline
                @volumechange="persistVolume"
                @play="persistPaused"
                @pause="persistPaused"
                @error="retryStream"
            />
            <video
                v-else
                :key="src"
                ref="media"
                class="block aspect-video w-full"
                :src="src"
                preload="auto"
                playsinline
                @volumechange="persistVolume"
                @play="persistPaused"
                @pause="persistPaused"
            />
        </component>
    </PreviewShell>
    <!-- File preview: the on-demand skin brings its own full controls
         (seek bar, time display, volume, speed, fullscreen). The player
         element only owns the store — the skin provides layout and controls. -->
    <component v-else :is="'video-player'" class="block w-full">
        <component :is="'video-neutral-skin'">
            <hlsjs-video
                v-if="hls"
                :key="`${src}:${generation}`"
                ref="media"
                class="block aspect-video w-full"
                :source="hlsSource"
                preload="auto"
                playsinline
                @volumechange="persistVolume"
                @play="persistPaused"
                @pause="persistPaused"
            />
            <video
                v-else
                :key="src"
                ref="media"
                class="block aspect-video w-full"
                :src="src"
                preload="auto"
                playsinline
                @volumechange="persistVolume"
                @play="persistPaused"
                @pause="persistPaused"
            />
        </component>
    </component>
</template>
