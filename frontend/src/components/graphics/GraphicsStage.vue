<script setup lang="ts">
import { computed, ref, unref } from 'vue'
import { useElementSize } from '@vueuse/core'
import { useI18n } from 'vue-i18n'
import {
    graphicDragPosition,
    graphicFitSize,
    graphicResizeFromCorner,
    graphicSnapPosition,
    graphicSelectionRect,
} from '@/composables/graphicsLayout'
import { useGraphicMetadata } from '@/composables/graphicMetadata'
import type { ManualGraphicLayer } from '@/composables/manualGraphics'
import GraphicLayerPreview from './GraphicLayerPreview.vue'

type Pair = [number, number]
type Mode = 'move' | 'resize' | 'resize-start'

/** The single frame showing every layer; the selected layer can be moved and resized here. */
const props = defineProps<{
    channel: number
    canvas: Pair
    /** Layers with any unsaved layout already merged into their settings. */
    layers: ManualGraphicLayer[]
    selected?: number
}>()
const emit = defineEmits<{
    select: [layer: number | undefined]
    layout: [layer: number, value: { position?: Pair; size?: Pair }]
}>()
const { t } = useI18n()
const surface = ref<HTMLElement>()
const { width: previewWidth, height: previewHeight } = useElementSize(surface)
const guides = ref<[boolean, boolean]>([false, false])
const dragging = ref<{ pointer: number; x: number; y: number; origin: Pair; size: Pair; aspect: Pair; mode: Mode }>()

const ordered = computed(() => [...props.layers].sort((a, b) => a.layer - b.layer))
const current = computed(() => props.layers.find((layer) => layer.layer === props.selected))
const source = computed(() => current.value?.settings?.source?.trim() ?? '')
const meta = useGraphicMetadata(
    () => props.channel,
    () => source.value,
)
const isHtml = computed(() => /^https?:\/\//i.test(source.value) || /\.html?$/i.test(source.value))
const sourceSize = computed<Pair | undefined>(() => {
    const info = unref(meta) as { width?: number; height?: number } | undefined
    return info?.width && info?.height ? [info.width, info.height] : undefined
})
const position = computed<Pair>(() => current.value?.settings?.position ?? [0, 0])
/** Without an explicit size, the prepared surface is the cropped region at native resolution. */
const cropDimensions = computed<Pair | undefined>(() => {
    const crop = current.value?.settings?.crop
    return crop ? [crop[2], crop[3]] : undefined
})
const dimensions = computed<Pair | undefined>(() => {
    if (isHtml.value) {
        // For HTML `size` is the page viewport; the placed region is the crop.
        if (cropDimensions.value) return cropDimensions.value

        return current.value?.settings?.size ?? [1280, 720]
    }

    return current.value?.settings?.size ?? cropDimensions.value ?? sourceSize.value ?? undefined
})
const aspect = computed(() => cropDimensions.value ?? sourceSize.value ?? dimensions.value)
const canResize = computed(() => positiveSize(dimensions.value) && positiveSize(aspect.value))
const canFit = computed(() => !!current.value && positiveSize(aspect.value))
const previewScale = computed(() => previewWidth.value / props.canvas[0])

const style = computed(() => ({
    left: `${(position.value[0] / props.canvas[0]) * 100}%`,
    top: `${(position.value[1] / props.canvas[1]) * 100}%`,
    width: `${((dimensions.value?.[0] ?? 100) / props.canvas[0]) * 100}%`,
    height: `${((dimensions.value?.[1] ?? 100) / props.canvas[1]) * 100}%`,
}))
const selection = computed(
    () =>
        dimensions.value &&
        graphicSelectionRect(position.value, dimensions.value, props.canvas, [previewWidth.value, previewHeight.value]),
)
const selectionStyle = computed(() =>
    selection.value?.compact
        ? {
              left: `${selection.value.left}px`,
              top: `${selection.value.top}px`,
              width: `${selection.value.width}px`,
              height: `${selection.value.height}px`,
          }
        : style.value,
)
const resizeCorners = computed<('resize-start' | 'resize')[]>(() =>
    selection.value?.compact ? ['resize'] : ['resize-start', 'resize'],
)
const resizeStyle = computed(() =>
    selection.value?.compact
        ? {
              left: `${selection.value.left + selection.value.width}px`,
              top: `${selection.value.top + selection.value.height}px`,
          }
        : {
              left: `${((position.value[0] + (dimensions.value?.[0] ?? 0)) / props.canvas[0]) * 100}%`,
              top: `${((position.value[1] + (dimensions.value?.[1] ?? 0)) / props.canvas[1]) * 100}%`,
          },
)

function positiveSize(value?: Pair): value is Pair {
    return !!value && value.every((dimension) => Number.isFinite(dimension) && dimension > 0)
}

function emitLayout(value: { position?: Pair; size?: Pair }) {
    if (props.selected !== undefined) emit('layout', props.selected, value)
}

function down(event: PointerEvent, mode: Mode = 'move') {
    if (event.button !== 0 || !canResize.value) return
    dragging.value = {
        pointer: event.pointerId,
        x: event.clientX,
        y: event.clientY,
        origin: [...position.value],
        size: [...dimensions.value!],
        aspect: [...aspect.value!],
        mode,
    }
    surface.value?.setPointerCapture(event.pointerId)
    event.preventDefault()
}

function move(event: PointerEvent) {
    const drag = dragging.value
    const bounds = surface.value?.getBoundingClientRect()
    if (!drag || drag.pointer !== event.pointerId || !bounds?.width || !bounds.height) return
    const delta: Pair = [event.clientX - drag.x, event.clientY - drag.y]
    const preview: Pair = [bounds.width, bounds.height]
    if (drag.mode !== 'move') {
        emitLayout(
            graphicResizeFromCorner(
                drag.origin,
                drag.size,
                delta,
                props.canvas,
                preview,
                drag.aspect,
                drag.mode === 'resize-start',
                event.shiftKey,
            ),
        )
    } else {
        const snapped = graphicSnapPosition(
            graphicDragPosition(drag.origin, delta, props.canvas, preview),
            drag.size,
            props.canvas,
            preview,
        )
        guides.value = snapped.guides
        emitLayout({ position: snapped.position })
    }
}

function endDrag() {
    dragging.value = undefined
    guides.value = [false, false]
}

function key(event: KeyboardEvent, mode: Mode = 'move') {
    const delta: Record<string, Pair> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }
    const direction = delta[event.key]
    if (!direction) return
    event.preventDefault()
    const step = event.shiftKey ? 10 : 2
    if (mode !== 'move' && canResize.value) {
        if (event.shiftKey) {
            const width = (direction[0] || direction[1]) * step
            emitLayout(
                graphicResizeFromCorner(
                    [...position.value],
                    dimensions.value!,
                    [width, (width * aspect.value![1]) / aspect.value![0]],
                    props.canvas,
                    props.canvas,
                    aspect.value!,
                    mode === 'resize-start',
                    true,
                ),
            )
        } else {
            emitLayout(
                graphicResizeFromCorner(
                    [...position.value],
                    dimensions.value!,
                    [direction[0] * step, direction[1] * step],
                    props.canvas,
                    props.canvas,
                    aspect.value!,
                    mode === 'resize-start',
                ),
            )
        }
    } else if (mode === 'move') {
        emitLayout({ position: [position.value[0] + direction[0] * step, position.value[1] + direction[1] * step] })
    }
}

function fit() {
    if (!canFit.value) return
    const size = graphicFitSize(aspect.value!, props.canvas)
    const fitted = [0, 1].map((axis) => {
        const value = Number.isFinite(position.value[axis]) ? position.value[axis] : 0
        return Math.round(Math.max(0, Math.min(props.canvas[axis] - size[axis], value)) / 2) * 2
    }) as Pair
    emitLayout({ size, position: fitted })
}
</script>

<template>
    <div class="min-w-0">
        <div class="flex flex-wrap items-center justify-between gap-2 mb-1">
            <p class="text-sm font-semibold">{{ t('graphicsCanvas.title') }} · {{ canvas[0] }} × {{ canvas[1] }}</p>
            <button type="button" class="btn btn-xs" :disabled="!canFit" @click="fit">
                {{ t('graphicsCanvas.fit') }}
            </button>
        </div>
        <div
            ref="surface"
            class="relative overflow-hidden bg-base-300 border border-base-content/30 rounded-sm touch-none"
            :style="{
                aspectRatio: `${canvas[0]} / ${canvas[1]}`,
                backgroundImage:
                    'conic-gradient(color-mix(in srgb, currentColor 8%, transparent) 25%, transparent 0 50%, color-mix(in srgb, currentColor 8%, transparent) 0 75%, transparent 0)',
                backgroundSize: '20px 20px',
            }"
            @pointerdown.self="emit('select', undefined)"
            @pointermove="move"
            @pointerup="endDrag"
            @pointercancel="endDrag"
            @lostpointercapture="endDrag"
        >
            <div class="absolute inset-0 pointer-events-none" style="isolation: isolate">
                <GraphicLayerPreview
                    v-for="layer in ordered"
                    :key="layer.layer"
                    :channel="channel"
                    :layer="layer"
                    :canvas="canvas"
                    :preview-scale="previewScale"
                    :selected="layer.layer === selected"
                    @select="emit('select', layer.layer)"
                />
            </div>
            <button
                v-if="current && dimensions"
                type="button"
                class="absolute z-10 border border-info cursor-move p-0 bg-transparent"
                :class="{ 'border-dashed': selection?.compact }"
                :style="selectionStyle"
                :aria-label="t('graphicsCanvas.move')"
                @pointerdown="down"
                @keydown="key"
            />
            <div
                v-if="guides[0]"
                class="absolute inset-y-0 left-1/2 border-l border-info pointer-events-none z-20"
                aria-hidden="true"
            />
            <div
                v-if="guides[1]"
                class="absolute inset-x-0 top-1/2 border-t border-info pointer-events-none z-20"
                aria-hidden="true"
            />
            <template v-if="current && canResize">
                <button
                    v-for="corner in resizeCorners"
                    :key="corner"
                    type="button"
                    class="absolute z-20 w-4 h-4 border border-info bg-base-100 cursor-nwse-resize flex items-center justify-center"
                    :class="{ '-translate-x-full -translate-y-full': corner === 'resize' }"
                    :style="corner === 'resize' ? resizeStyle : { left: style.left, top: style.top }"
                    :aria-label="t('graphicsCanvas.resize')"
                    :title="t('graphicsCanvas.resize')"
                    @pointerdown.stop="down($event, corner)"
                    @keydown="key($event, corner)"
                >
                    <i class="bi-arrows-angle-expand text-xs" aria-hidden="true" />
                </button>
            </template>
            <p v-if="!layers.length" class="absolute inset-0 flex items-center justify-center text-sm opacity-60">
                {{ t('graphicsPage.noLayers') }}
            </p>
        </div>
        <p class="text-xs text-base-content/70 mt-1">{{ t('graphicsCanvas.help') }}</p>
        <p v-if="selection?.compact" class="text-xs text-base-content/70">{{ t('graphicsCanvas.compact') }}</p>
    </div>
</template>
