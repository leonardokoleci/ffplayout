<script setup lang="ts">
import { onMounted, onBeforeUnmount, computed, ref, shallowRef } from 'vue'
import { useI18n } from 'vue-i18n'
import type MoqWatch from '@moq/watch/element'
import { wallClockTime } from '@moq/hang/catalog'
import { authFetch } from '@/composables/authFetch'
import type { moqDiagnostics } from '@/composables/moqDiagnostics'
import { refreshMoqTicketOnDisconnect } from '@/composables/moqTicketRefresh'
import { resumeMoqAudio } from '@/composables/moqAudioResume'
import { synchronizeMoqAudioLevel } from '@/composables/moqAudioLevelSync'
import { moqRelayUrl, type MoqBootstrap } from '@/composables/moqConnection'
import { readPreviewState, savePreviewState } from '@/composables/previewPersist'
import { previewStateLog } from '@/composables/previewDebug'
import PreviewShell from '@/components/utils/PreviewShell.vue'

const props = withDefaults(defineProps<{ channel: number; publicAccess?: boolean; audioMeter?: boolean }>(), {
    publicAccess: false,
})
const emit = defineEmits<{
    audioLevel: [level: AudioLevel | null]
    latency: [milliseconds: number | null]
    unavailable: [reason: string]
}>()
const { t } = useI18n()
// Explicitly opt in before mounting; production and public playback stay quiet.
const diagnosticsEnabled =
    import.meta.env.DEV && !props.publicAccess && new URLSearchParams(location.search).get('diagnostics') === '1'
const host = ref<HTMLElement>()
const status = ref('')
const error = ref(false)
const connectionState = ref<'connecting' | 'waiting' | ''>('connecting')
const connectionMessage = computed(() =>
    error.value
        ? status.value
        : connectionState.value === 'waiting'
          ? t('config.moqWaiting')
          : connectionState.value === 'connecting'
            ? t('config.moqConnecting')
            : '',
)
const measurements = shallowRef<ReturnType<typeof moqDiagnostics>>()
const report = ref('')
const shellPaused = ref(true)
const shellMuted = ref(false)
const shellVolume = ref(1)
let player: MoqWatch | undefined
let disposed = false
let unavailableReported = false
let connected = false
let startupTimer: ReturnType<typeof setTimeout> | undefined
let latencyTimer: ReturnType<typeof setInterval> | undefined
let latencyBaseMs = 0
let latencyEma: number | undefined
// The element forces its volume signal to 0 while muted, so the last audible
// value has to be tracked here to keep persisting it.
let lastVolume: number | null = null
// A volume-bar drag made while muted, before the element discards it.
let mutedDragVolume: number | null = null

function reportUnavailable(reason: unknown) {
    if (disposed || unavailableReported) return
    unavailableReported = true
    if (startupTimer) {
        clearTimeout(startupTimer)
        startupTimer = undefined
    }
    emit('latency', 0)
    emit('unavailable', reason instanceof Error ? reason.message : String(reason))
}

async function loadConfig(signal?: AbortSignal): Promise<MoqBootstrap> {
    const path = `${props.publicAccess ? '/moq/config' : '/api/moq/config'}?channel=${props.channel}`
    return props.publicAccess
        ? await fetch(path, { cache: 'no-store', signal }).then(async (response) => {
              if (!response.ok) throw new Error(t('config.moqPublicUnavailable'))
              return (await response.json()) as MoqBootstrap
          })
        : await authFetch<MoqBootstrap>(path, { signal })
}

async function connect(prefetched?: MoqBootstrap, signal?: AbortSignal) {
    if (disposed) return
    error.value = false
    try {
        const config = prefetched ?? (await loadConfig(signal))
        if (disposed || signal?.aborted || !player) return
        const relay = moqRelayUrl(config, props.channel)
        latencyBaseMs = Number.isFinite(config.delay_ms) ? Math.max(0, config.delay_ms) : 0
        player.setAttribute('delay', `${config.delay_ms}ms`)
        player.name = config.broadcast
        player.url = relay
    } catch (reason) {
        if (!disposed && !signal?.aborted) {
            error.value = true
            status.value = reason instanceof Error ? reason.message : String(reason)
            reportUnavailable(reason)
        }
        throw reason
    }
}

onMounted(async () => {
    status.value = t('config.moqLoading')
    try {
        const config = await loadConfig()
        if (disposed) return
        await import('@moq/watch/element')
        if (disposed || !host.value) return
        player = document.createElement('moq-watch')
        const canvas = document.createElement('canvas')
        canvas.addEventListener('click', () => {
            if (player) player.paused = !player.paused
        })
        player.append(canvas)
        host.value.append(player)
        // Restoring inside the element's own scheduler: the constructor's
        // deferred mute effect would otherwise run after a synchronous restore
        // and reset the volume to its internal default. A no-dependency effect
        // runs exactly once, after the constructor's effects, so it wins.
        const element = player
        element.signals.run(() => {
            const stored = readPreviewState()
            // The element equates volume 0 with muted, so a stored zero carries
            // no information and would only re-trigger that coupling.
            const storedVolume = stored.volume !== null && stored.volume > 0 ? stored.volume : null
            lastVolume = storedVolume
            if (storedVolume !== null) element.volume = storedVolume
            element.paused = stored.paused === true
            // Restored after volume so the element captures it as its pre-mute value.
            if (stored.muted !== null) element.muted = stored.muted
            shellPaused.value = stored.paused === true
            shellMuted.value = stored.muted ?? false
            shellVolume.value = storedVolume ?? element.volume
            if (import.meta.env.DEV) {
                previewStateLog('moq-restore', {
                    stored,
                    appliedVolume: storedVolume,
                    appliedMuted: stored.muted,
                    appliedPaused: stored.paused === true,
                    elementVolume: element.controls.volume.peek(),
                    elementMuted: element.controls.muted.peek(),
                })
            }
        })
        player.buffer = 100 as MoqWatch['buffer']
        player.signals.run((effect) => {
            const state = effect.get(player!.connection.status)
            const broadcast = effect.get(player!.broadcast.out.status)
            connected = state === 'connected'
            if (connected && startupTimer) {
                clearTimeout(startupTimer)
                startupTimer = undefined
            }
            connectionState.value = state !== 'connected' ? 'connecting' : broadcast === 'offline' ? 'waiting' : ''
        })
        player.signals.run((effect) => {
            const paused = effect.get(player!.controls.paused)
            if (disposed) return
            shellPaused.value = paused
            if (import.meta.env.DEV) previewStateLog('moq-playback-change', { paused })
            savePreviewState({ paused })
        })
        player.signals.run((effect) => {
            const volume = effect.get(player!.controls.volume)
            const muted = effect.get(player!.controls.muted)
            if (disposed) return
            // The element forces its volume signal to 0 while muted, and when
            // unmuted it snaps the volume back to its internal pre-mute value,
            // discarding a volume-bar drag made while muted. Persist the last
            // audible value instead, and re-apply such a discarded drag.
            shellMuted.value = muted
            if (muted) {
                if (volume > 0) mutedDragVolume = volume
                shellVolume.value = lastVolume ?? volume
                if (import.meta.env.DEV) {
                    previewStateLog('moq-volumechange-muted', { elementVolume: volume, savedVolume: lastVolume })
                }
                savePreviewState({ volume: lastVolume, muted: true })
                return
            }
            shellVolume.value = volume
            if (mutedDragVolume !== null) {
                const dragged = mutedDragVolume
                mutedDragVolume = null
                if (volume !== dragged) {
                    if (import.meta.env.DEV) {
                        previewStateLog('moq-drag-correction', { dragged, snappedBackTo: volume })
                    }
                    player!.controls.volume.set(dragged)
                    return
                }
            }
            if (volume > 0) lastVolume = volume
            if (import.meta.env.DEV) {
                previewStateLog('moq-volumechange', { savedVolume: volume, savedMuted: muted, lastVolume })
            }
            savePreviewState({ volume, muted: false })
        })
        startupTimer = setTimeout(() => {
            if (!disposed && !connected) reportUnavailable('MoQ connection timeout')
        }, 12_000)
        resumeMoqAudio(player.signals, player.audio.out.context, player.controls, document, window)
        if (diagnosticsEnabled) {
            const { moqDiagnostics } = await import('@/composables/moqDiagnostics')
            if (disposed) return
            measurements.value = moqDiagnostics(player)
            player.signals.run((effect) => {
                const failure = effect.get(player!.connection.error)
                const catalog = effect.get(player!.broadcast.out.catalog)
                const paused = effect.get(player!.controls.paused)
                error.value = Boolean(failure)
                status.value = failure
                    ? failure.message
                    : catalog
                      ? paused
                          ? t('config.moqPaused')
                          : t('config.moqPlaying')
                      : t('config.moqWaiting')
            })
        }
        if (props.audioMeter && !props.publicAccess) {
            synchronizeMoqAudioLevel(player, (level) => emit('audioLevel', level))
        }
        if (!props.publicAccess) {
            refreshMoqTicketOnDisconnect(player.signals, player.connection, (signal) => connect(undefined, signal))
        }
        emit('latency', 0)
        latencyTimer = setInterval(() => {
            const video = player?.renderer.out.timestamp.peek()
            if (!player || player.paused || document.hidden || video === undefined) {
                emit('latency', 0)
                return
            }

            let sample: number | undefined
            const clock = player.broadcast.out.catalog.peek()?.clock
            if (clock) {
                try {
                    const wall = wallClockTime(clock, Math.floor(video), 1000).getTime()
                    sample = Math.max(0, Date.now() - wall)
                } catch {
                    sample = undefined
                }
            }

            if (sample === undefined) {
                const target = player.sync.now()
                sample = target === undefined ? undefined : latencyBaseMs + Math.max(0, target - video)
            }
            if (sample === undefined) return

            latencyEma = latencyEma === undefined ? sample : latencyEma * 0.8 + sample * 0.2
            emit('latency', latencyEma)
        }, 250)
        await connect(config)
    } catch (reason) {
        error.value = true
        status.value = reason instanceof Error ? reason.message : String(reason)
        reportUnavailable(reason)
    }
})

onBeforeUnmount(() => {
    disposed = true
    if (startupTimer) {
        clearTimeout(startupTimer)
        startupTimer = undefined
    }
    if (latencyTimer) {
        clearInterval(latencyTimer)
        latencyTimer = undefined
    }
    latencyEma = undefined
    measurements.value?.close()
    if (player) {
        player.paused = true
        player.url = undefined
        player.signals.close()
    }
    host.value?.replaceChildren()
})

function togglePause() {
    if (player) player.paused = !player.paused
}

function toggleMute() {
    if (player) player.muted = !shellMuted.value
}

function setVolume(volume: number) {
    if (!player) return
    shellVolume.value = volume
    if (volume > 0 && shellMuted.value) player.muted = false
    player.controls.volume.set(volume)
}

async function copyDiagnostics() {
    const text = measurements.value?.report() ?? ''
    try {
        await navigator.clipboard.writeText(text)
    } catch {
        report.value = text
    }
}
</script>
<template>
    <PreviewShell
        :paused="shellPaused"
        :muted="shellMuted"
        :volume="shellVolume"
        :message="connectionMessage"
        :status="status"
        :status-error="error"
        :diagnostics="diagnosticsEnabled"
        @toggle-pause="togglePause"
        @toggle-mute="toggleMute"
        @volume="setVolume"
    >
        <div ref="host" class="moq-host w-full" />
        <template #diagnostics>
            <details v-if="diagnosticsEnabled && measurements" class="mt-2 text-sm">
                <summary class="cursor-pointer">{{ t('config.moqDiagnostics') }}</summary>
                <pre class="overflow-auto text-xs">{{ JSON.stringify(measurements.snapshot.value, null, 2) }}</pre>
                <button type="button" class="btn btn-xs" @click="copyDiagnostics">
                    {{ t('config.moqCopyDiagnostics') }}
                </button>
                <textarea
                    v-if="report"
                    :value="report"
                    readonly
                    class="textarea w-full"
                    :aria-label="t('config.moqDiagnostics')"
                />
            </details>
        </template>
    </PreviewShell>
</template>
<style scoped>
.moq-host :deep(moq-watch) {
    display: block;
    width: 100%;
}
.moq-host :deep(canvas) {
    display: block;
    width: 100%;
    aspect-ratio: 16 / 9;
    background: #000;
}
</style>
