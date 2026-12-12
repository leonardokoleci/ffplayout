<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useGraphicMetadata } from '@/composables/graphicMetadata'
import FontPicker from '@/components/graphics/FontPicker.vue'
import GraphicSourceInfo from './GraphicSourceInfo.vue'
import { useI18n } from 'vue-i18n'
import GraphicPositionEditor from '@/components/graphics/GraphicPositionEditor.vue'
import GraphicLayoutStudio from '@/components/graphics/GraphicLayoutStudio.vue'
import { useConfig } from '@/stores/config'
import FileBrowserModal from '@/components/utils/FileBrowserModal.vue'
import type { BrowserLoader } from '@/composables/fileBrowser'
import {
    graphicActions,
    graphicSourceIsHtml,
    graphicSourceIsText,
    graphicSourceKind,
    defaultTextSettings,
    newTextGraphicEvent,
    newGraphicEvent,
    cropForAspect,
    htmlLayoutFromSize,
    type GraphicAction,
    type AnimationEasing,
    type AnimationPreset,
    type GraphicEvent,
    type GraphicScaleFilter,
    type GraphicTextSettings,
} from '@/composables/playlistGraphics'
import { usePlaylistGraphicsValidation } from '@/composables/playlistGraphicsValidation'

type Tab = 'source' | 'timing' | 'layout' | 'animation' | 'playback' | 'changes'
type Phase = 'in' | 'continuous' | 'out'

const model = defineModel<unknown>()
const props = defineProps<{
    duration: number
    channel: number
    load: BrowserLoader
    manual?: boolean
    embedded?: boolean
    fixedLayer?: boolean
    canvasOverride?: [number, number]
    /** Leave positioning to a shared stage instead of an embedded preview. */
    hidePositionEditor?: boolean
    /** Hide size/crop fields while keeping timing and repeat controls. */
    hideGeometry?: boolean
    hideLayout?: boolean
}>()
const emit = defineEmits<{ validity: [valid: boolean] }>()
const { t } = useI18n()
const configStore = useConfig()
const canvas = computed<[number, number]>(
    () =>
        props.canvasOverride ?? [
            configStore.playoutSaved.program?.width ?? configStore.playoutSaved.output.width,
            configStore.playoutSaved.program?.height ?? configStore.playoutSaved.output.height,
        ],
)
const { modified, events, issues, canSave } = usePlaylistGraphicsValidation(
    () => model.value,
    () => props.duration,
)
const selected = ref<number | undefined>(0)
const tab = ref<Tab>('source')
const browsing = ref<number>()
const beyondEnd = computed(() => events.value?.some((event) => event.at >= props.duration))
const extensions = [
    'png',
    'gif',
    'avif',
    'mov',
    'qt',
    'mp4',
    'm4v',
    'mkv',
    'webm',
    'avi',
    'ts',
    'm2ts',
    'mts',
    'html',
    'htm',
]

const animationPhases: Phase[] = ['in', 'continuous', 'out']
const animationPresets: AnimationPreset[] = [
    'none',
    'fade',
    'slide_left',
    'slide_right',
    'slide_up',
    'slide_down',
    'slide_fade_left',
    'slide_fade_right',
    'slide_fade_up',
    'slide_fade_down',
    'zoom_in',
    'zoom_out',
    'pulse',
    'float',
    'sway',
]
const continuousAnimationPresets: readonly AnimationPreset[] = ['pulse', 'float', 'sway']
const animationEasings: AnimationEasing[] = [
    'linear',
    'ease_in',
    'ease_out',
    'ease_in_out',
    'ease_in_out_sine',
    'ease_out_quint',
    'smooth',
    'ease_out_back',
    'ease_out_elastic',
    'ease_out_bounce',
]
const animationPhaseLabels = {
    in: 'graphicsEditor.animationIn',
    continuous: 'graphicsEditor.animationContinuous',
    out: 'graphicsEditor.animationOut',
} as const

function animationPhaseLabel(phase: keyof typeof animationPhaseLabels) {
    return t(animationPhaseLabels[phase])
}

function animationAvailablePresets(phase: Phase) {
    return phase === 'continuous'
        ? animationPresets
        : animationPresets.filter((preset) => !continuousAnimationPresets.includes(preset))
}

function animationUsesDistance(preset: AnimationPreset | undefined) {
    return !!preset && preset !== 'none' && preset !== 'fade'
}

function animationDistanceIsPercent(preset: AnimationPreset | undefined) {
    return preset === 'zoom_in' || preset === 'zoom_out' || preset === 'pulse'
}

function animationDistanceLabel(preset: AnimationPreset | undefined) {
    return animationDistanceIsPercent(preset)
        ? t('graphicsEditor.animationDistancePercent')
        : t('graphicsEditor.animationDistance')
}

const positionFields = [
    { label: 'x', axis: 0 },
    { label: 'y', axis: 1 },
]
const mediaKindLabels = {
    browser: 'graphicsEditor.mediaTypeBrowser',
    animated: 'graphicsEditor.mediaTypeAnimated',
    image: 'graphicsEditor.mediaTypeImage',
    text: 'graphicsEditor.mediaTypeText',
} as const

/* ---------- selection and layout mode ---------- */

const current = computed(() => (selected.value === undefined ? undefined : events.value?.[selected.value]))
const sourcePath = computed(() => (current.value?.action === 'take' ? current.value.source?.trim() : undefined))
const mediaInfo = useGraphicMetadata(
    () => props.channel,
    () => sourcePath.value,
)
const sourceKind = computed(() => graphicSourceKind(sourcePath.value, mediaInfo.value?.source_duration ?? undefined))
const isTextSource = computed(() => graphicSourceIsText(sourcePath.value))
const textSettings = computed<GraphicTextSettings>(() => current.value?.text ?? defaultTextSettings())
const mediaKindLabel = computed(() => t(mediaKindLabels[sourceKind.value]))

/** Embedded (e.g. the layer dialog) has no room for tabs: every section is stacked instead. */
const stacked = computed(() => !!props.embedded)
const showTimeline = computed(() => !props.manual && (!props.embedded || (events.value?.length ?? 0) > 1))

const tabs = computed<Tab[]>(() => {
    const event = current.value
    if (!event) return []
    if (event.action === 'take') {
        const list: Tab[] = ['source']
        if (!props.manual) list.push('timing')
        list.push('layout')
        if (!props.hideLayout) list.push('animation')
        if (sourceKind.value === 'animated') list.push('playback')
        return list
    }
    if (event.action === 'update') return ['timing', 'changes']
    return ['timing']
})
const activeTab = computed<Tab | undefined>(() => (tabs.value.includes(tab.value) ? tab.value : tabs.value[0]))

function panel(name: Tab) {
    return stacked.value ? tabs.value.includes(name) : activeTab.value === name
}

function tabLabel(name: Tab) {
    return t(`graphicsEditor.tabs.${name}`)
}

watch(canSave, (valid) => emit('validity', valid), { immediate: true, flush: 'sync' })

function select(index: number) {
    selected.value = index
    browsing.value = undefined
}

/* ---------- issues ---------- */

function rowIssues(index: number) {
    return issues.value.filter((issue) => issue.index === index)
}
const otherIssues = computed(() => issues.value.filter((issue) => issue.index !== selected.value))

/* ---------- timeline ---------- */

function basename(source?: string) {
    return source?.trim().split(/[\\/]/).filter(Boolean).pop() ?? ''
}

function formatTime(seconds: number) {
    return `${Number.isInteger(seconds) ? seconds : seconds.toFixed(1)} s`
}

function explicitSpan(event: GraphicEvent): number | undefined {
    const value = event.duration ?? event.hold
    return typeof value === 'number' ? value : undefined
}

const total = computed(() =>
    Math.max(props.duration || 0, 1, ...(events.value ?? []).map((event) => event.at + (explicitSpan(event) ?? 0))),
)
const ticks = computed(() => [0, 0.25, 0.5, 0.75, 1].map((fraction) => +(total.value * fraction).toFixed(2)))

const lanes = computed(() => {
    const rows = (events.value ?? []).map((event, index) => ({ event, index }))
    const result: { key: string; label: string; items: typeof rows }[] = []
    const global = rows.filter((row) => row.event.action === 'clear_all')
    if (global.length) result.push({ key: 'all', label: t('graphicsEditor.allLayers'), items: global })
    const layers = new Map<number, typeof rows>()
    for (const row of rows) {
        if (row.event.action === 'clear_all') continue
        const layer = row.event.layer ?? 0
        if (!layers.has(layer)) layers.set(layer, [])
        layers.get(layer)!.push(row)
    }
    for (const layer of [...layers.keys()].sort((a, b) => a - b)) {
        result.push({ key: `l${layer}`, label: `${t('graphicsEditor.layer')} ${layer}`, items: layers.get(layer)! })
    }
    return result
})

function blockStyle(event: GraphicEvent) {
    const left = Math.min(Math.max(event.at, 0) / total.value, 0.98) * 100
    const span = event.action === 'take' ? (explicitSpan(event) ?? total.value - event.at) : 0
    const width = Math.min(Math.max((span / total.value) * 100, 3), 100 - left)
    return { left: `${left}%`, width: `${width}%` }
}

function blockClass(event: GraphicEvent) {
    switch (event.action) {
        case 'take':
            return 'bg-primary/20 border-primary/60'
        case 'update':
            return 'bg-info/20 border-info/60'
        case 'visibility':
            return 'bg-secondary/20 border-secondary/60'
        default:
            return 'bg-base-300 border-base-content/40'
    }
}

function blockLabel(event: GraphicEvent) {
    return event.action === 'take' && event.source
        ? basename(event.source)
        : t(`graphicsEditor.actions.${event.action}`)
}

/* ---------- editing ---------- */

function publish(value: GraphicEvent[]) {
    modified.value = true
    model.value = value
}

function updateText(patch: Partial<GraphicTextSettings>) {
    if (selected.value === undefined) return
    update(selected.value, {
        text: {
            ...textSettings.value,
            ...patch,
        } as GraphicTextSettings,
    })
}

function updateBackground(patch: Partial<NonNullable<GraphicTextSettings['background']>>) {
    const background = textSettings.value.background ?? {
        color: '#000000',
        opacity: 0.8,
        padding: 4,
    }
    updateText({ background: { ...background, ...patch } })
}

function updateScroll(patch: Partial<NonNullable<GraphicTextSettings['scroll']>>) {
    const scroll = textSettings.value.scroll ?? {
        direction: 'none' as const,
        speed: 100,
        repeat: -1,
    }
    updateText({ scroll: { ...scroll, ...patch } })
}

function toggleBackground(event: Event) {
    updateText({ background: checked(event) ? { color: '#000000', opacity: 0.8, padding: 4 } : null })
}

function update(index: number, patch: Partial<GraphicEvent>) {
    const next = events.value!.slice()
    next[index] = { ...next[index], ...patch }
    if ('duration' in patch) delete next[index].hold
    publish(next)
}

function optional(index: number, key: string, enabled: boolean, value: unknown) {
    const next = events.value!.map((event) => ({ ...event }))
    if (key === 'duration') delete next[index].hold
    if (enabled) next[index][key] = value
    else delete next[index][key]
    publish(next)
}

function number(event: Event): number {
    return (event.target as HTMLInputElement).valueAsNumber
}

/** Run `fn` only for a real number, so clearing a field never writes NaN into the model. */
function withNumber(event: Event, fn: (value: number) => void) {
    const value = number(event)
    if (Number.isFinite(value)) fn(value)
}

function text(event: Event): string {
    return (event.target as HTMLInputElement).value
}

function checked(event: Event): boolean {
    return (event.target as HTMLInputElement).checked
}

function htmlFps(index: number, event: Event) {
    const value = number(event)
    update(index, { html_fps: Number.isFinite(value) ? Math.max(1, Math.min(120, Math.round(value))) : 60 })
}

function captureInterval(index: number, event: Event) {
    const value = number(event)
    update(index, {
        capture_interval_ms: Number.isFinite(value) ? Math.max(16, Math.min(1000, Math.round(value))) : 100,
    })
}

function animationPart(index: number, phase: Phase) {
    return (
        events.value![index].animation?.[phase] ?? {
            preset: 'none' as const,
            duration: 0.5,
            easing: 'ease_out' as const,
            distance: 0,
        }
    )
}

/** Picking "none" removes the phase entirely, so untouched animations stay out of the JSON. */
function animationUpdate(index: number, phase: Phase, patch: Record<string, unknown>) {
    const next = events.value!.map((event) => ({ ...event }))
    const animation: Record<string, unknown> = { ...(next[index].animation ?? {}) }
    if (patch.preset === 'none') delete animation[phase]
    else animation[phase] = { ...animationPart(index, phase), ...patch }
    if (Object.keys(animation).length) next[index].animation = animation as GraphicEvent['animation']
    else delete next[index].animation
    publish(next)
}

/** Only used by "update" events; take events get their numbers from GraphicLayoutStudio. */
function setPosition(index: number, axis: number, value: number) {
    const tuple = [...(events.value![index].position ?? [0, 0])] as [number, number]
    tuple[axis] = value
    update(index, { position: tuple })
}

/** The preview frame a crop region is chosen in: the media size or the browser viewport. */
function cropSourceSize(event: GraphicEvent): [number, number] | undefined {
    if (graphicSourceIsHtml(event.source)) return [event.size?.[0] ?? 1280, event.size?.[1] ?? 720]
    const info = mediaInfo.value as { width?: number; height?: number } | undefined

    return info?.width && info?.height ? [info.width, info.height] : undefined
}

function graphicSourceSize(event: GraphicEvent): [number, number] {
    return cropSourceSize(event) ?? [8192, 8192]
}

/**
 * Stage layout for HTML sources: `size` is the viewport, so resizing the
 * placed region adjusts the crop rectangle instead of the page viewport.
 */
function layout(
    index: number,
    value: { position?: [number, number]; size?: [number, number]; crop?: [number, number, number, number] | null },
) {
    const event = events.value![index]
    if (value.crop !== undefined) {
        update(index, value)
        return
    }
    if (event.crop != null && value.size) {
        const patch: Partial<GraphicEvent> = {}
        if (graphicSourceIsHtml(event.source)) {
            const viewport = event.size ?? ([1280, 720] as [number, number])
            const resized = htmlLayoutFromSize(event.crop, viewport, value.size)
            patch.size = resized.size
            patch.crop = resized.crop
        } else {
            patch.size = value.size
            patch.crop = cropForAspect(event.crop, value.size, graphicSourceSize(event))
        }
        if (value.position) patch.position = value.position
        update(index, patch)
        return
    }
    update(index, value)
}

/* ---------- list actions ---------- */

function add() {
    const rows = events.value ?? []
    const layer = Math.max(0, ...rows.map((event) => event.layer ?? 0)) + 1
    publish([...rows, newGraphicEvent('take', rows.at(-1)?.at ?? 0, layer)])
    selected.value = rows.length
    tab.value = 'source'
}

function addText() {
    const rows = events.value ?? []
    const layer = Math.max(0, ...rows.map((event) => event.layer ?? 0)) + 1
    publish([...rows, newTextGraphicEvent(rows.at(-1)?.at ?? 0, layer)])
    selected.value = rows.length
    tab.value = 'source'
}

function duplicate(index: number) {
    const rows = events.value!.slice()
    rows.splice(index + 1, 0, JSON.parse(JSON.stringify(rows[index])) as GraphicEvent)
    browsing.value = undefined
    publish(rows)
    selected.value = index + 1
}

function remove(index: number) {
    browsing.value = undefined
    publish(events.value!.filter((_, i) => i !== index))
    selected.value = undefined
}

function sort() {
    browsing.value = undefined
    publish(events.value!.slice().sort((a, b) => a.at - b.at))
    selected.value = undefined
}

function action(index: number, value: GraphicAction) {
    const rows = events.value!.slice()
    rows[index] = newGraphicEvent(value, rows[index].at, rows[index].layer ?? 1)
    browsing.value = undefined
    publish(rows)
}

function source(path: string) {
    if (browsing.value !== undefined) update(browsing.value, { source: path })
}
</script>

<template>
    <section :class="embedded ? 'pt-3' : 'mt-4 border-t border-base-content/30 pt-3'">
        <div v-if="!embedded" class="flex items-center justify-between gap-2">
            <h4 class="font-bold">
                {{ t('graphicsEditor.title') }}
                <span class="badge badge-sm">{{ t('graphicsEditor.experimental') }}</span>
            </h4>
            <span v-if="events && !manual" class="text-sm">{{ events.length }}/256</span>
        </div>
        <p v-if="!embedded && !manual" class="text-sm text-base-content/70 my-2">
            {{ t('graphicsEditor.help') }}
        </p>
        <p v-if="events === undefined" role="alert" class="text-warning text-sm">
            {{ t('graphicsEditor.unsupported') }}
        </p>
        <p v-if="beyondEnd" role="status" class="text-warning text-sm mb-2">{{ t('graphicsEditor.beyondEnd') }}</p>
        <ul v-if="otherIssues.length" role="alert" class="text-error text-sm mb-2 space-y-1">
            <li v-for="(issue, i) in otherIssues" :key="i">
                <button v-if="issue.index >= 0" type="button" class="link text-start" @click="select(issue.index)">
                    {{ blockLabel(events![issue.index]) }}: {{ t(`graphicsEditor.errors.${issue.code}`) }}
                </button>
                <span v-else>{{ t(`graphicsEditor.errors.${issue.code}`) }}</span>
            </li>
        </ul>
        <p v-if="!manual && !modified && canSave && (issues.length || events === undefined)" class="text-sm my-2">
            {{ t('graphicsEditor.preserve') }}
        </p>

        <!-- Toolbar -->
        <div v-if="showTimeline" class="flex flex-wrap gap-2 my-2">
            <button
                v-if="events"
                type="button"
                class="btn btn-sm btn-primary"
                :disabled="events.length >= 256"
                @click="add"
            >
                <i class="bi-plus-lg" />{{ t('graphicsEditor.add') }}
            </button>
            <button v-if="events" type="button" class="btn btn-sm" :disabled="events.length >= 256" @click="addText">
                <i class="bi-fonts" />{{ t('graphicsText.addText') }}
            </button>
            <button v-if="events && events.length > 1" type="button" class="btn btn-sm" @click="sort">
                {{ t('graphicsEditor.sort') }}
            </button>
            <button v-if="!embedded && model != null" type="button" class="btn btn-sm btn-ghost" @click="publish([])">
                {{ t('graphicsEditor.clear') }}
            </button>
        </div>

        <!-- Timeline: one lane per layer, one block per event -->
        <div
            v-if="showTimeline && events?.length"
            class="overflow-x-auto rounded-box border border-base-300 bg-base-200/40"
        >
            <div class="min-w-[32rem] p-2">
                <div class="relative mr-3 ml-[5.5rem] mb-1 h-5 text-xs text-base-content/60" aria-hidden="true">
                    <span
                        v-for="tick in ticks"
                        :key="tick"
                        class="absolute -translate-x-1/2"
                        :style="{ left: `${(tick / total) * 100}%` }"
                    >
                        {{ formatTime(tick) }}
                    </span>
                </div>
                <div v-for="lane in lanes" :key="lane.key" class="flex items-center gap-2 py-0.5">
                    <span class="w-20 shrink-0 truncate text-xs text-base-content/70">{{ lane.label }}</span>
                    <div class="relative mr-3 h-9 flex-1 rounded-sm bg-base-100">
                        <button
                            v-for="item in lane.items"
                            :key="item.index"
                            type="button"
                            class="absolute top-1 bottom-1 min-w-6 overflow-hidden rounded-sm border px-1.5 text-start text-xs leading-6 whitespace-nowrap"
                            :class="[
                                blockClass(item.event),
                                selected === item.index ? 'ring-2 ring-base-content' : '',
                                rowIssues(item.index).length ? 'outline-2 outline-error' : '',
                            ]"
                            :style="blockStyle(item.event)"
                            :aria-pressed="selected === item.index"
                            :title="`${blockLabel(item.event)}, ${formatTime(item.event.at)}`"
                            @click="select(item.index)"
                        >
                            <i
                                v-if="rowIssues(item.index).length"
                                class="bi-exclamation-triangle-fill text-error mr-1"
                            />{{ blockLabel(item.event) }}
                        </button>
                    </div>
                </div>
            </div>
        </div>

        <!-- Inspector: tabs in the playlist, stacked sections when embedded -->
        <div
            v-if="current && selected !== undefined"
            class="@container"
            :class="[stacked ? '' : 'mt-3 rounded-box border border-base-300', showTimeline && stacked ? 'mt-3' : '']"
        >
            <div v-if="showTimeline && !stacked" class="flex items-center gap-2 border-b border-base-300 p-2">
                <div class="min-w-0 flex-1">
                    <div class="truncate font-medium">{{ blockLabel(current) }}</div>
                    <div class="text-xs text-base-content/60">
                        {{ t(`graphicsEditor.actions.${current.action}`) }}, {{ formatTime(current.at) }}
                    </div>
                </div>
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :disabled="events!.length >= 256"
                    :aria-label="t('graphicsEditor.duplicate')"
                    :title="t('graphicsEditor.duplicate')"
                    @click="duplicate(selected)"
                >
                    <i class="bi-copy" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :aria-label="t('graphicsEditor.remove')"
                    :title="t('graphicsEditor.remove')"
                    @click="remove(selected)"
                >
                    <i class="bi-trash" />
                </button>
            </div>

            <div v-if="!stacked && tabs.length > 1" role="tablist" class="tabs tabs-border px-2 pt-1 overflow-x-auto">
                <button
                    v-for="name in tabs"
                    :key="name"
                    type="button"
                    role="tab"
                    class="tab whitespace-nowrap"
                    :class="{ 'tab-active': activeTab === name }"
                    :aria-selected="activeTab === name"
                    @click="tab = name"
                >
                    {{ tabLabel(name) }}
                </button>
            </div>

            <ul v-if="rowIssues(selected).length" role="alert" class="text-error text-sm px-3 pt-3">
                <li v-for="(issue, i) in rowIssues(selected)" :key="i">
                    {{ t(`graphicsEditor.errors.${issue.code}`) }}
                </li>
            </ul>

            <div :class="stacked ? 'grid gap-3' : 'p-3'">
                <!-- Source -->
                <section v-if="panel('source')" :class="stacked ? 'rounded-box border border-base-300 p-3' : ''">
                    <h3 v-if="stacked" class="font-semibold mb-3">{{ tabLabel('source') }}</h3>
                    <div v-if="isTextSource" class="grid grid-cols-1 @sm:grid-cols-2 gap-3">
                        <label class="fieldset @sm:col-span-2">
                            <span>{{ t('graphicsText.text') }}</span>
                            <textarea
                                :value="textSettings.text"
                                class="textarea w-full"
                                rows="4"
                                @input="updateText({ text: text($event) })"
                            />
                        </label>
                        <label class="fieldset">
                            <span>{{ t('graphicsText.font') }}</span>
                            <FontPicker
                                :model-value="textSettings.font_family"
                                @update:model-value="
                                    (value: string | null | undefined) => updateText({ font_family: value ?? null })
                                "
                            />
                        </label>
                        <label class="fieldset">
                            <span>{{ t('graphicsText.weight') }}</span>
                            <select
                                :value="textSettings.font_weight ?? 'normal'"
                                class="select select-sm w-full"
                                @change="
                                    updateText({ font_weight: text($event) as GraphicTextSettings['font_weight'] })
                                "
                            >
                                <option value="normal">{{ t('graphicsText.normal') }}</option>
                                <option value="semibold">{{ t('graphicsText.semibold') }}</option>
                                <option value="bold">{{ t('graphicsText.bold') }}</option>
                            </select>
                        </label>
                        <label class="fieldset">
                            <span>{{ t('graphicsText.size') }}</span>
                            <input
                                :value="textSettings.font_size"
                                type="number"
                                min="1"
                                step="0.5"
                                class="input input-sm w-full"
                                @input="withNumber($event, (value) => updateText({ font_size: value }))"
                            />
                        </label>
                        <label class="fieldset">
                            <span>{{ t('graphicsText.spacing') }}</span>
                            <input
                                :value="textSettings.line_spacing"
                                type="number"
                                min="0"
                                step="0.5"
                                class="input input-sm w-full"
                                @input="withNumber($event, (value) => updateText({ line_spacing: value }))"
                            />
                        </label>
                        <label class="fieldset">
                            <span>{{ t('graphicsText.color') }}</span>
                            <input
                                :value="textSettings.text_color"
                                type="color"
                                class="input input-sm w-full cursor-pointer"
                                @input="updateText({ text_color: text($event) })"
                            />
                        </label>
                        <label class="fieldset">
                            <span>{{ t('graphicsText.opacity') }}</span>
                            <input
                                :value="textSettings.text_opacity"
                                type="number"
                                min="0"
                                max="1"
                                step="0.01"
                                class="input input-sm w-full"
                                @input="withNumber($event, (value) => updateText({ text_opacity: value }))"
                            />
                        </label>
                        <div class="@sm:col-span-2">
                            <label class="flex gap-2 items-center">
                                <input
                                    type="checkbox"
                                    class="toggle toggle-sm"
                                    :checked="!!textSettings.background"
                                    @change="toggleBackground($event)"
                                />
                                {{ t('graphicsText.background') }}
                            </label>
                            <div v-if="textSettings.background" class="grid grid-cols-1 @sm:grid-cols-3 gap-3 mt-2">
                                <label class="fieldset">
                                    <span>{{ t('graphicsText.boxColor') }}</span>
                                    <input
                                        :value="textSettings.background.color"
                                        type="color"
                                        class="input input-sm w-full cursor-pointer"
                                        @input="updateBackground({ color: text($event) })"
                                    />
                                </label>
                                <label class="fieldset">
                                    <span>{{ t('graphicsText.boxOpacity') }}</span>
                                    <input
                                        :value="textSettings.background.opacity"
                                        type="number"
                                        min="0"
                                        max="1"
                                        step="0.01"
                                        class="input input-sm w-full"
                                        @input="withNumber($event, (value) => updateBackground({ opacity: value }))"
                                    />
                                </label>
                                <label class="fieldset">
                                    <span>{{ t('graphicsText.padding') }}</span>
                                    <input
                                        :value="textSettings.background.padding"
                                        type="number"
                                        min="0"
                                        step="1"
                                        class="input input-sm w-full"
                                        @input="withNumber($event, (value) => updateBackground({ padding: value }))"
                                    />
                                </label>
                            </div>
                        </div>
                        <div class="@sm:col-span-2">
                            <label class="fieldset">
                                <span>{{ t('graphicsText.scroll') }}</span>
                                <select
                                    :value="textSettings.scroll?.direction ?? 'none'"
                                    class="select select-sm w-full"
                                    @change="
                                        updateScroll({
                                            direction: text($event) as
                                                'none' | 'left_to_right' | 'right_to_left' | 'up' | 'down',
                                        })
                                    "
                                >
                                    <option value="none">{{ t('graphicsText.scrollNone') }}</option>
                                    <option value="left_to_right">
                                        {{ t('graphicsText.scrollLeftToRight') }}
                                    </option>
                                    <option value="right_to_left">
                                        {{ t('graphicsText.scrollRightToLeft') }}
                                    </option>
                                    <option value="up">{{ t('graphicsText.scrollUp') }}</option>
                                    <option value="down">{{ t('graphicsText.scrollDown') }}</option>
                                </select>
                            </label>
                            <div
                                v-if="textSettings.scroll && textSettings.scroll.direction !== 'none'"
                                class="grid grid-cols-1 @sm:grid-cols-2 gap-3 mt-2"
                            >
                                <label class="fieldset">
                                    <span>{{ t('graphicsText.speed') }}</span>
                                    <input
                                        :value="textSettings.scroll.speed"
                                        type="number"
                                        min="1"
                                        step="1"
                                        class="input input-sm w-full"
                                        @input="withNumber($event, (value) => updateScroll({ speed: value }))"
                                    />
                                </label>
                                <label class="fieldset">
                                    <span>{{ t('graphicsText.repeat') }}</span>
                                    <input
                                        :value="textSettings.scroll.repeat"
                                        type="number"
                                        min="-1"
                                        step="1"
                                        class="input input-sm w-full"
                                        @input="withNumber($event, (value) => updateScroll({ repeat: value }))"
                                    />
                                    <p class="label">{{ t('graphicsText.repeatHelp') }}</p>
                                </label>
                            </div>
                        </div>
                    </div>
                    <div v-else class="grid grid-cols-1 @sm:grid-cols-2 gap-3">
                        <label class="fieldset @sm:col-span-2">
                            <span class="flex items-center gap-2">
                                {{ t('graphicsEditor.source') }}
                                <span
                                    v-if="current.source"
                                    class="badge badge-sm badge-outline"
                                    :title="t('graphicsEditor.mediaType')"
                                >
                                    {{ mediaKindLabel }}
                                </span>
                            </span>
                            <span class="join w-full">
                                <input
                                    :value="current.source"
                                    type="text"
                                    :placeholder="t('graphicsEditor.sourcePlaceholder')"
                                    class="input input-sm join-item min-w-0 w-full"
                                    @input="update(selected, { source: text($event) })"
                                />
                                <button
                                    type="button"
                                    class="btn btn-sm join-item"
                                    :aria-label="t('fileBrowser.title')"
                                    @click="browsing = selected"
                                >
                                    <i class="bi-folder2-open" />
                                </button>
                            </span>
                            <GraphicSourceInfo :info="mediaInfo" />
                        </label>
                        <label v-if="manual" class="fieldset">
                            <span>{{ t('graphicsEditor.layer') }}</span>
                            <input
                                :value="current.layer"
                                :disabled="fixedLayer"
                                type="number"
                                min="0"
                                step="1"
                                class="input input-sm w-full"
                                @input="withNumber($event, (value) => update(selected!, { layer: value }))"
                            />
                        </label>
                        <div v-if="sourceKind !== 'browser'" class="@sm:col-span-2">
                            <label class="fieldset">
                                <span>{{ t('graphicsPage.scaleFilter') }}</span>
                                <select
                                    :value="current.scale_filter ?? (current.high_quality === false ? 'fast' : 'bilinear')"
                                    class="select select-sm w-full"
                                    @change="update(selected!, { scale_filter: text($event) as GraphicScaleFilter })"
                                >
                                    <option value="fast">{{ t('graphicsPage.filterFast') }}</option>
                                    <option value="bilinear">{{ t('graphicsPage.filterBilinear') }}</option>
                                    <option value="bicubic">{{ t('graphicsPage.filterBicubic') }}</option>
                                    <option value="lanczos">{{ t('graphicsPage.filterLanczos') }}</option>
                                    <option value="nearest">{{ t('graphicsPage.filterNearest') }}</option>
                                </select>
                            </label>
                            <p class="text-xs text-base-content/70 mt-1">{{ t('graphicsPage.filterHelp') }}</p>
                        </div>
                        <details v-if="sourceKind === 'browser'" class="@sm:col-span-2">
                            <summary class="cursor-pointer text-sm">{{ t('graphicsEditor.advanced') }}</summary>
                            <div class="grid grid-cols-1 @sm:grid-cols-2 gap-3 mt-2">
                                <label class="fieldset">
                                    <span>{{ t('graphicsPage.htmlFps') }}</span>
                                    <input
                                        :value="current.html_fps ?? 60"
                                        type="number"
                                        min="1"
                                        max="120"
                                        step="1"
                                        class="input input-sm w-full"
                                        @input="htmlFps(selected!, $event)"
                                    />
                                </label>
                                <label class="fieldset">
                                    <span>{{ t('graphicsPage.captureInterval') }}</span>
                                    <input
                                        :value="current.capture_interval_ms ?? 100"
                                        type="number"
                                        min="16"
                                        max="1000"
                                        step="1"
                                        class="input input-sm w-full"
                                        @input="captureInterval(selected!, $event)"
                                    />
                                </label>
                                <p class="text-xs text-base-content/70 @sm:col-span-2">
                                    {{ t('graphicsPage.htmlTimingHelp') }}
                                </p>
                            </div>
                        </details>
                    </div>
                </section>

                <!-- Timing -->
                <section v-if="panel('timing')" :class="stacked ? 'rounded-box border border-base-300 p-3' : ''">
                    <h3 v-if="stacked" class="font-semibold mb-3">{{ tabLabel('timing') }}</h3>
                    <div class="grid grid-cols-1 @sm:grid-cols-2 gap-3">
                        <label v-if="!manual" class="fieldset">
                            <span>{{ t('graphicsEditor.at') }} (s)</span>
                            <input
                                :value="current.at"
                                type="number"
                                min="0"
                                step="0.01"
                                class="input input-sm w-full"
                                @input="withNumber($event, (value) => update(selected!, { at: value }))"
                            />
                        </label>
                        <label v-if="!manual" class="fieldset">
                            <span>{{ t('graphicsEditor.action') }}</span>
                            <select
                                :value="current.action"
                                class="select select-sm w-full"
                                @change="action(selected!, text($event) as GraphicAction)"
                            >
                                <option v-for="value in graphicActions" :key="value" :value="value">
                                    {{ t(`graphicsEditor.actions.${value}`) }}
                                </option>
                            </select>
                        </label>
                        <label v-if="current.action !== 'clear_all'" class="fieldset">
                            <span>{{ t('graphicsEditor.layer') }}</span>
                            <input
                                :value="current.layer"
                                :disabled="fixedLayer"
                                type="number"
                                min="0"
                                step="1"
                                class="input input-sm w-full"
                                @input="withNumber($event, (value) => update(selected!, { layer: value }))"
                            />
                        </label>
                        <label v-if="current.action === 'visibility'" class="flex items-center gap-2">
                            <input
                                type="checkbox"
                                class="toggle toggle-sm"
                                :checked="current.visible"
                                @change="update(selected!, { visible: checked($event) })"
                            />
                            {{ t('graphicsEditor.visible') }}
                        </label>
                    </div>
                </section>

                <!-- Layout (take): stage preview, then the shared layout panel, then opacity and stacking -->
                <section v-if="panel('layout')" :class="stacked ? 'rounded-box border border-base-300 p-3' : ''">
                    <h3 v-if="stacked" class="font-semibold mb-3">{{ tabLabel('layout') }}</h3>
                    <div class="grid gap-3">
                        <GraphicPositionEditor
                            v-if="
                                current.source && canvas[0] > 0 && canvas[1] > 0 && !hidePositionEditor && !hideLayout
                            "
                            :key="selected"
                            :channel="channel"
                            :source="current.source"
                            :canvas="canvas"
                            :position="current.position ?? [0, 0]"
                            :size="current.size ?? undefined"
                            :crop="current.crop ?? undefined"
                            :source-size="
                                mediaInfo?.width && mediaInfo?.height ? [mediaInfo.width, mediaInfo.height] : undefined
                            "
                            :opacity="current.opacity ?? undefined"
                            :text="isTextSource ? (current.text ?? undefined) : undefined"
                            @layout="layout(selected!, $event)"
                        />
                        <GraphicLayoutStudio
                            v-if="!hideGeometry && !hideLayout"
                            class="@2xl:grid-cols-2 items-start"
                            :settings="current"
                            :channel="channel"
                            :canvas="canvas"
                            @patch="update(selected!, $event)"
                        />
                        <div class="grid grid-cols-1 @sm:grid-cols-2 gap-3">
                            <label class="fieldset">
                                <span>{{ t('graphicsEditor.opacity') }}</span>
                                <input
                                    :value="current.opacity ?? 1"
                                    type="number"
                                    min="0"
                                    max="1"
                                    step="0.05"
                                    class="input input-sm w-full"
                                    @input="withNumber($event, (value) => update(selected!, { opacity: value }))"
                                />
                            </label>
                            <label class="fieldset">
                                <span>{{ t('graphicsEditor.z_index') }}</span>
                                <input
                                    :value="current.z_index ?? 0"
                                    type="number"
                                    step="1"
                                    class="input input-sm w-full"
                                    @input="withNumber($event, (value) => update(selected!, { z_index: value }))"
                                />
                            </label>
                        </div>
                    </div>
                </section>

                <!-- Animation: presets first, details only once a preset is chosen -->
                <section v-if="panel('animation')" :class="stacked ? 'rounded-box border border-base-300 p-3' : ''">
                    <h3 v-if="stacked" class="font-semibold">{{ t('graphicsEditor.animationTitle') }}</h3>
                    <p class="text-xs text-base-content/70 mb-3" :class="stacked ? 'mt-1' : ''">
                        {{ t('graphicsEditor.animationHelp') }}
                    </p>
                    <div class="divide-y divide-base-300">
                        <div v-for="phase in animationPhases" :key="phase" class="grid gap-2 py-3 first:pt-0 last:pb-0">
                            <div class="grid grid-cols-[7rem_minmax(0,1fr)] items-center gap-2">
                                <span class="text-sm font-medium">
                                    {{ animationPhaseLabel(phase) }}
                                </span>
                                <select
                                    :value="animationPart(selected!, phase).preset"
                                    class="select select-sm w-full"
                                    @change="animationUpdate(selected!, phase, { preset: text($event) })"
                                >
                                    <option
                                        v-for="preset in animationAvailablePresets(phase)"
                                        :key="preset"
                                        :value="preset"
                                    >
                                        {{ t(`graphicsEditor.animationPresets.${preset}`) }}
                                    </option>
                                </select>
                            </div>
                            <div
                                v-if="animationPart(selected!, phase).preset !== 'none'"
                                class="grid gap-2 pl-[7.5rem]"
                                :class="
                                    animationUsesDistance(animationPart(selected!, phase).preset)
                                        ? 'grid-cols-3'
                                        : 'grid-cols-2'
                                "
                            >
                                <label class="fieldset">
                                    <span class="text-xs">{{ t('graphicsEditor.animationDuration') }}</span>
                                    <input
                                        :value="animationPart(selected!, phase).duration"
                                        type="number"
                                        min="0"
                                        step="0.1"
                                        class="input input-sm w-full"
                                        @input="
                                            withNumber($event, (value) =>
                                                animationUpdate(selected!, phase, { duration: value }),
                                            )
                                        "
                                    />
                                </label>
                                <label class="fieldset">
                                    <span class="text-xs">{{ t('graphicsEditor.animationEasing') }}</span>
                                    <select
                                        :value="animationPart(selected!, phase).easing ?? 'ease_out'"
                                        class="select select-sm w-full"
                                        @change="animationUpdate(selected!, phase, { easing: text($event) })"
                                    >
                                        <option v-for="easing in animationEasings" :key="easing" :value="easing">
                                            {{ t(`graphicsEditor.animationEasings.${easing}`) }}
                                        </option>
                                    </select>
                                </label>
                                <label
                                    v-if="animationUsesDistance(animationPart(selected!, phase).preset)"
                                    class="fieldset"
                                >
                                    <span class="text-xs">{{
                                        animationDistanceLabel(animationPart(selected!, phase).preset)
                                    }}</span>
                                    <input
                                        :value="animationPart(selected!, phase).distance"
                                        type="number"
                                        min="0"
                                        :max="
                                            animationDistanceIsPercent(animationPart(selected!, phase).preset)
                                                ? 100
                                                : undefined
                                        "
                                        step="1"
                                        class="input input-sm w-full"
                                        @input="
                                            withNumber($event, (value) =>
                                                animationUpdate(selected!, phase, { distance: value }),
                                            )
                                        "
                                    />
                                </label>
                            </div>
                        </div>
                    </div>
                </section>

                <!-- Playback -->
                <section v-if="panel('playback')" :class="stacked ? 'rounded-box border border-base-300 p-3' : ''">
                    <h3 v-if="stacked" class="font-semibold mb-3">{{ tabLabel('playback') }}</h3>
                    <div class="grid grid-cols-1 @sm:grid-cols-2 gap-3">
                        <div class="fieldset">
                            <label class="fieldset">
                                <span>{{ t('graphicsEditor.source_repeat') }}</span>
                                <select
                                    :value="(current.source_repeat ?? 'forever') === 'forever' ? 'forever' : 'count'"
                                    class="select select-sm w-full"
                                    @change="
                                        update(selected!, { source_repeat: text($event) === 'forever' ? 'forever' : 1 })
                                    "
                                >
                                    <option value="count">{{ t('graphicsEditor.count') }}</option>
                                    <option value="forever">{{ t('graphicsEditor.forever') }}</option>
                                </select>
                            </label>
                            <input
                                v-if="(current.source_repeat ?? 'forever') !== 'forever'"
                                :value="current.source_repeat ?? 1"
                                type="number"
                                min="1"
                                step="1"
                                :aria-label="t('graphicsEditor.source_repeat')"
                                class="input input-sm w-full"
                                @input="withNumber($event, (value) => update(selected!, { source_repeat: value }))"
                            />
                        </div>
                        <label class="fieldset">
                            <span>{{ t('graphicsEditor.source_end') }}</span>
                            <select
                                :value="current.source_end ?? 'hide'"
                                class="select select-sm w-full"
                                @change="update(selected!, { source_end: text($event) as 'hide' | 'hold_last' })"
                            >
                                <option value="hide">{{ t('graphicsEditor.hide') }}</option>
                                <option value="hold_last">{{ t('graphicsEditor.holdLast') }}</option>
                            </select>
                        </label>
                        <p class="text-xs text-base-content/70 @sm:col-span-2">
                            {{ t(manual ? 'graphicsPage.repeatHelp' : 'graphicsEditor.repeatHelp') }}
                        </p>
                    </div>
                </section>

                <!-- Changes (update): each property is opt-in -->
                <section v-if="panel('changes')" :class="stacked ? 'rounded-box border border-base-300 p-3' : ''">
                    <h3 v-if="stacked" class="font-semibold mb-3">{{ tabLabel('changes') }}</h3>
                    <div class="grid grid-cols-1 @sm:grid-cols-2 gap-3">
                        <div v-if="!hideGeometry" class="@sm:col-span-2">
                            <label class="flex items-center gap-2">
                                <input
                                    type="checkbox"
                                    class="toggle toggle-sm"
                                    :checked="current.position != null"
                                    @change="optional(selected!, 'position', checked($event), [0, 0])"
                                />
                                {{ t('graphicsEditor.position') }}
                            </label>
                            <div v-if="current.position != null" class="grid grid-cols-2 gap-2 mt-2">
                                <label v-for="f in positionFields" :key="f.label" class="fieldset">
                                    <span>{{ t(`graphicsEditor.${f.label}`) }} (px)</span>
                                    <input
                                        :value="current.position[f.axis]"
                                        type="number"
                                        step="1"
                                        class="input input-sm w-full"
                                        @input="withNumber($event, (value) => setPosition(selected!, f.axis, value))"
                                    />
                                </label>
                            </div>
                        </div>
                        <div v-for="field in ['opacity', 'z_index'] as const" :key="field">
                            <label class="flex items-center gap-2">
                                <input
                                    type="checkbox"
                                    class="toggle toggle-sm"
                                    :checked="current[field] != null"
                                    @change="optional(selected!, field, checked($event), field === 'opacity' ? 1 : 0)"
                                />
                                {{ t(`graphicsEditor.${field}`) }}
                            </label>
                            <input
                                v-if="current[field] != null"
                                :value="current[field]"
                                type="number"
                                :min="field === 'opacity' ? 0 : undefined"
                                :max="field === 'opacity' ? 1 : undefined"
                                :step="field === 'opacity' ? 0.05 : 1"
                                :aria-label="t(`graphicsEditor.${field}`)"
                                class="input input-sm w-full mt-2"
                                @input="withNumber($event, (value) => update(selected!, { [field]: value }))"
                            />
                        </div>
                    </div>
                </section>
            </div>
        </div>
        <p v-else-if="events?.length" class="text-sm text-base-content/70 my-3">
            {{ t('graphicsEditor.selectHint') }}
        </p>
        <p v-else-if="events && showTimeline" class="text-sm text-base-content/70 my-3">
            {{ t('graphicsEditor.empty') }}
        </p>

        <details v-if="model != null && !embedded" class="text-sm mt-3">
            <summary class="cursor-pointer">JSON</summary>
            <pre class="overflow-auto max-h-60 bg-base-200 rounded p-2 mt-2 text-xs">{{
                JSON.stringify(model, null, 2)
            }}</pre>
        </details>
        <FileBrowserModal
            :show="browsing !== undefined"
            :initial-path="browsing === undefined ? '' : (events?.[browsing]?.source ?? '')"
            path-format="relative"
            :extensions="extensions"
            :load="load"
            @select="source"
            @close="browsing = undefined"
        />
    </section>
</template>
