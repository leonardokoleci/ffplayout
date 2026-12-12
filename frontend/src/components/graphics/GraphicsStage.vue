<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, unref, watch } from 'vue'
import { useElementSize } from '@vueuse/core'
import { useI18n } from 'vue-i18n'
import {
    graphicDragPosition,
    graphicFitSize,
    graphicLayoutSnapshot,
    graphicResizeFromHandle,
    graphicRestorePatch,
    graphicSnapPosition,
    graphicSnapResize,
    graphicSelectionRect,
    type GraphicAlignmentGuide,
    type GraphicAlignmentRect,
    type GraphicLayoutSnapshot,
    type GraphicResizeHandle,
} from '@/composables/graphicsLayout'
import { useGraphicMetadata } from '@/composables/graphicMetadata'
import type { ManualGraphicLayer } from '@/composables/manualGraphics'
import {
    clampGraphicCrop,
    fullGraphicCrop,
    graphicCropFromHandle,
    grownHtmlViewport,
    type GraphicCropHandle,
} from '@/composables/playlistGraphics'
import GraphicLayerPreview from './GraphicLayerPreview.vue'

type Pair = [number, number]
type Crop = [number, number, number, number]
type Mode = 'move' | GraphicResizeHandle
type Tool = 'move' | 'resize' | 'crop'
/** Snapshot of the layer when a crop gesture starts. All crop math derives from it, so nothing drifts. */
type CropBase = { crop: Crop; position: Pair; size: Pair }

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
    edit: [layer: number]
    layout: [layer: number, value: { position?: Pair; size?: Pair; crop?: Crop | null; handle?: GraphicResizeHandle }]
}>()
const { t } = useI18n()
const surface = ref<HTMLElement>()
const { width: previewWidth, height: previewHeight } = useElementSize(surface)
const guides = ref<GraphicAlignmentGuide[]>([])
const verticalGuides = computed(() => guides.value.filter((guide) => guide.axis === 0))
const horizontalGuides = computed(() => guides.value.filter((guide) => guide.axis === 1))
const dragging = ref<{
    pointer: number
    x: number
    y: number
    origin: Pair
    size: Pair
    aspect: Pair
    mode: Mode
    crop: Crop | null
    recorded: boolean
}>()
const cropping = ref<{
    pointer: number
    x: number
    y: number
    mode: GraphicCropHandle
    base: CropBase
    recorded: boolean
}>()
const history = ref<Record<number, GraphicLayoutSnapshot[]>>({})
const tool = ref<Tool>('move')

const ordered = computed(() => [...props.layers].sort((a, b) => a.layer - b.layer))
/** Canvas-only hidden layers: purely a preview aid, never sent to the engine. */
const canvasHidden = ref<Set<number>>(new Set())
/** `visible` only controls the editor canvas; the engine always renders running layers. */
const drawnLayers = computed(() =>
    ordered.value.filter((layer) => layer.visible !== false && !canvasHidden.value.has(layer.layer)),
)
const current = computed(() => props.layers.find((layer) => layer.layer === props.selected))

function toggleCanvasHidden(layer: number) {
    const next = new Set(canvasHidden.value)
    if (next.has(layer)) {
        next.delete(layer)
    } else {
        next.add(layer)
    }
    canvasHidden.value = next
}
const source = computed(() => current.value?.settings?.source?.trim() ?? '')
const meta = useGraphicMetadata(
    () => props.channel,
    () => source.value,
)
const isHtml = computed(() => /^https?:\/\//i.test(source.value) || /\.html?$/i.test(source.value))
/** Native sizes the preview measured in the browser, used when backend metadata has no dimensions. */
const measured = ref<Record<number, { source: string; size: Pair }>>({})
const sourceSize = computed<Pair | undefined>(() => {
    const info = unref(meta) as { width?: number; height?: number } | undefined
    if (info?.width && info?.height) return [info.width, info.height]
    const seen = props.selected === undefined ? undefined : measured.value[props.selected]
    return seen && seen.source === source.value ? seen.size : undefined
})

function onMeasure(layer: ManualGraphicLayer, size: Pair) {
    const path = layer.settings?.source?.trim() ?? ''
    if (path) measured.value = { ...measured.value, [layer.layer]: { source: path, size } }
}
const position = computed<Pair>(() => current.value?.settings?.position ?? [0, 0])
/** Without an explicit size, the prepared surface is the cropped region at native resolution. */
const cropDimensions = computed<Pair | undefined>(() => {
    const crop = current.value?.settings?.crop
    return crop ? [crop[2], crop[3]] : undefined
})
const dimensions = computed<Pair | undefined>(() => {
    if (isHtml.value && cropDimensions.value) return cropDimensions.value
    if (isHtml.value) return current.value?.settings?.size ?? [1280, 720]

    return current.value?.settings?.size ?? cropDimensions.value ?? sourceSize.value ?? undefined
})
const aspect = computed(() => dimensions.value ?? sourceSize.value)
function layerDimensions(layer: ManualGraphicLayer): Pair | undefined {
    const layerSource = layer.settings?.source?.trim() ?? ''
    const html = /^https?:\/\//i.test(layerSource) || /\.html?$/i.test(layerSource)
    const crop = layer.settings?.crop
    if (html && crop) return [crop[2], crop[3]]
    if (html) return layer.settings?.size ?? ([1280, 720] as Pair)
    if (layer.settings?.size) return layer.settings.size
    if (crop) return [crop[2], crop[3]]
    const seen = measured.value[layer.layer]
    return seen && seen.source === layerSource ? seen.size : undefined
}
const peers = computed<GraphicAlignmentRect[]>(() =>
    props.layers
        .filter((layer) => layer.layer !== props.selected)
        .map((layer) => ({
            position: (layer.settings?.position ?? [0, 0]) as Pair,
            size: layerDimensions(layer),
        }))
        .filter((peer): peer is GraphicAlignmentRect => positiveSize(peer.size)),
)
const canResize = computed(() => positiveSize(dimensions.value) && positiveSize(aspect.value))
const canFit = computed(() => !!current.value && positiveSize(aspect.value))
const cropValue = computed<Crop | null>(() => current.value?.settings?.crop ?? null)
const cropSource = computed<Pair | undefined>(() => {
    if (!current.value?.settings?.source) return undefined
    if (isHtml.value) return current.value.settings.size ?? ([1280, 720] as Pair)
    if (sourceSize.value) return sourceSize.value
    if (cropValue.value) return [cropValue.value[0] + cropValue.value[2], cropValue.value[1] + cropValue.value[3]]

    return dimensions.value
})
const canCrop = computed(() => !!current.value?.settings?.source && positiveSize(cropSource.value))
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
const resizeHandles: { mode: GraphicResizeHandle; cursor: string; size: string }[] = [
    { mode: 'tl', cursor: 'cursor-nwse-resize', size: 'w-3 h-3' },
    { mode: 't', cursor: 'cursor-ns-resize', size: 'w-3 h-2' },
    { mode: 'tr', cursor: 'cursor-nesw-resize', size: 'w-3 h-3' },
    { mode: 'r', cursor: 'cursor-ew-resize', size: 'w-2 h-3' },
    { mode: 'br', cursor: 'cursor-nwse-resize', size: 'w-3 h-3' },
    { mode: 'b', cursor: 'cursor-ns-resize', size: 'w-3 h-2' },
    { mode: 'bl', cursor: 'cursor-nesw-resize', size: 'w-3 h-3' },
    { mode: 'l', cursor: 'cursor-ew-resize', size: 'w-2 h-3' },
]
const cropHandles: { mode: Exclude<GraphicCropHandle, 'move'>; cursor: string; size: string }[] = [
    { mode: 'resize-tl', cursor: 'cursor-nwse-resize', size: 'w-3 h-3' },
    { mode: 'resize-t', cursor: 'cursor-ns-resize', size: 'w-3 h-2' },
    { mode: 'resize-tr', cursor: 'cursor-nesw-resize', size: 'w-3 h-3' },
    { mode: 'resize-r', cursor: 'cursor-ew-resize', size: 'w-2 h-3' },
    { mode: 'resize-br', cursor: 'cursor-nwse-resize', size: 'w-3 h-3' },
    { mode: 'resize-b', cursor: 'cursor-ns-resize', size: 'w-3 h-2' },
    { mode: 'resize-bl', cursor: 'cursor-nesw-resize', size: 'w-3 h-3' },
    { mode: 'resize-l', cursor: 'cursor-ew-resize', size: 'w-2 h-3' },
]
const handleStyles = computed<Record<GraphicResizeHandle, { left: string; top: string }>>(() => {
    if (selection.value?.compact) {
        const { left, top, width, height } = selection.value
        const px = (value: number) => `${value}px`
        return {
            tl: { left: px(left), top: px(top) },
            t: { left: px(left + width / 2), top: px(top) },
            tr: { left: px(left + width), top: px(top) },
            r: { left: px(left + width), top: px(top + height / 2) },
            br: { left: px(left + width), top: px(top + height) },
            b: { left: px(left + width / 2), top: px(top + height) },
            bl: { left: px(left), top: px(top + height) },
            l: { left: px(left), top: px(top + height / 2) },
        }
    }
    return percentHandles()
})
const cropHandleStyles = computed<Record<GraphicResizeHandle, { left: string; top: string }>>(() => percentHandles())

function percentHandles(): Record<GraphicResizeHandle, { left: string; top: string }> {
    const x = position.value[0] / props.canvas[0]
    const y = position.value[1] / props.canvas[1]
    const width = (dimensions.value?.[0] ?? 0) / props.canvas[0]
    const height = (dimensions.value?.[1] ?? 0) / props.canvas[1]
    const pct = (value: number) => `${value * 100}%`
    return {
        tl: { left: pct(x), top: pct(y) },
        t: { left: pct(x + width / 2), top: pct(y) },
        tr: { left: pct(x + width), top: pct(y) },
        r: { left: pct(x + width), top: pct(y + height / 2) },
        br: { left: pct(x + width), top: pct(y + height) },
        b: { left: pct(x + width / 2), top: pct(y + height) },
        bl: { left: pct(x), top: pct(y + height) },
        l: { left: pct(x), top: pct(y + height / 2) },
    }
}

function positiveSize(value?: Pair): value is Pair {
    return !!value && value.every((dimension) => Number.isFinite(dimension) && dimension > 0)
}

function cropHandleKey(mode: Exclude<GraphicCropHandle, 'move'>): GraphicResizeHandle {
    return mode.replace('resize-', '') as GraphicResizeHandle
}

const even = (value: number) => Math.round(value / 2) * 2

/** Snapshot taken when a crop gesture starts. */
function cropBase(): CropBase | undefined {
    const crop = cropValue.value
    const size = dimensions.value
    if (!crop || !positiveSize(size)) return undefined
    return { crop: [...crop], position: [...position.value], size: [...size] }
}

/** Source px per canvas px at gesture start. */
function cropScaleOf(base: CropBase): Pair {
    return [base.crop[2] / base.size[0], base.crop[3] / base.size[1]]
}

/**
 * clampGraphicCrop forces an even width but rounds x separately, which drags the opposite edge
 * along with the one being dragged. Pin the edges that are not being dragged back to the gesture start.
 */
function anchorCrop(next: Crop, base: CropBase, mode: GraphicCropHandle | undefined, limit: Pair): Crop {
    if (!mode || mode === 'move') return next
    const edge = mode.replace('resize-', '')
    const [bx, by, bw, bh] = base.crop
    const evenFloor = (value: number) => Math.max(2, Math.floor(value / 2) * 2)
    let [x, y, w, h] = next
    // Never let the crop grow past the edge that is being held still.
    if (edge.includes('l')) {
        w = Math.min(w, evenFloor(bx + bw))
        x = bx + bw - w
    } else if (edge.includes('r')) {
        w = Math.min(w, evenFloor(limit[0] - bx))
        x = bx
    }
    if (edge.includes('t')) {
        h = Math.min(h, evenFloor(by + bh))
        y = by + bh - h
    } else if (edge.includes('b')) {
        h = Math.min(h, evenFloor(limit[1] - by))
        y = by
    }

    return clampGraphicCrop([x, y, w, h], limit)
}

/** Crop plus the position/size changes that keep the remaining pixels fixed on the canvas. */
function cropPatch(requested: Crop, base: CropBase, mode?: GraphicCropHandle) {
    const patch: { crop: Crop; position: Pair; size?: Pair } = { crop: requested, position: base.position }
    let next: Crop

    if (isHtml.value) {
        const viewport = current.value?.settings?.size ?? ([1280, 720] as Pair)
        const grown = grownHtmlViewport(requested, viewport)
        next = anchorCrop(clampGraphicCrop(requested, grown), base, mode, grown)
        if (grown[0] !== viewport[0] || grown[1] !== viewport[1]) patch.size = grown
    } else {
        const limit = cropSource.value ?? ([8192, 8192] as Pair)
        next = anchorCrop(clampGraphicCrop(requested, limit), base, mode, limit)
    }
    patch.crop = next

    // canvas px per source px, frozen at gesture start
    const sx = base.size[0] / base.crop[2]
    const sy = base.size[1] / base.crop[3]

    // the crop's top-left moved, so move the box by the same amount (in canvas px)
    patch.position = [
        even(base.position[0] + (next[0] - base.crop[0]) * sx),
        even(base.position[1] + (next[1] - base.crop[1]) * sy),
    ]

    // explicit size on image/video: resize with the crop at the same scale (no stretching).
    // Without an explicit size, the box is derived from the crop automatically.
    if (!isHtml.value && current.value?.settings?.size) {
        patch.size = [even(next[2] * sx), even(next[3] * sy)]
    }
    console.log('CROPPATCH ' + JSON.stringify({ mode, base, requested, patch, selected: props.selected }))
    return patch
}

watch(
    () => props.selected,
    () => {
        tool.value = 'move'
    },
)

function emitLayout(value: { position?: Pair; size?: Pair; crop?: Crop | null; handle?: GraphicResizeHandle }) {
    if (props.selected !== undefined) emit('layout', props.selected, value)
}

const canUndo = computed(() => props.selected !== undefined && (history.value[props.selected]?.length ?? 0) > 0)

function record(layer: number | undefined, snapshot: GraphicLayoutSnapshot) {
    if (layer === undefined) return
    history.value = { ...history.value, [layer]: [...(history.value[layer] ?? []), snapshot].slice(-50) }
}

function undo() {
    const layer = props.selected
    if (layer === undefined) return
    const entries = history.value[layer] ?? []
    const snapshot = entries.at(-1)
    if (!snapshot) return
    history.value = { ...history.value, [layer]: entries.slice(0, -1) }
    guides.value = []
    emit('layout', layer, graphicRestorePatch(snapshot, cropValue.value))
}

function onUndoKey(event: KeyboardEvent) {
    if (!(event.ctrlKey || event.metaKey) || event.key.toLowerCase() !== 'z' || event.altKey) return
    const target = event.target
    if (
        target instanceof HTMLElement &&
        (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))
    )
        return
    if (!canUndo.value) return
    event.preventDefault()
    undo()
}

onMounted(() => window.addEventListener('keydown', onUndoKey))
onBeforeUnmount(() => window.removeEventListener('keydown', onUndoKey))

/**
 * The parent re-derives the crop from the new size's aspect ratio whenever a patch carries a size,
 * and discards the crop sent in the same patch. Send size/position first, then the exact crop.
 */
function emitCropLayout(patch: { crop: Crop; position: Pair; size?: Pair }) {
    const { crop, ...rest } = patch
    emitLayout(rest)
    emitLayout({ crop })
}

function down(event: PointerEvent, mode: Mode = 'move') {
    if (event.button !== 0 || !canResize.value || tool.value === 'crop') return
    if (tool.value === 'resize' && mode === 'move') return
    dragging.value = {
        pointer: event.pointerId,
        x: event.clientX,
        y: event.clientY,
        origin: [...position.value],
        size: [...dimensions.value!],
        aspect: [...aspect.value!],
        mode,
        crop: cropValue.value ? [...cropValue.value] : null,
        recorded: false,
    }
    surface.value?.setPointerCapture(event.pointerId)
    event.preventDefault()
}

function cropDown(event: PointerEvent, mode: GraphicCropHandle) {
    const base = cropBase()
    if (event.button !== 0 || !base || !cropSource.value) return
    cropping.value = { pointer: event.pointerId, x: event.clientX, y: event.clientY, mode, base, recorded: false }
    surface.value?.setPointerCapture(event.pointerId)
    event.preventDefault()
}

function cropKey(event: KeyboardEvent, mode: GraphicCropHandle) {
    const delta: Record<string, Pair> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }
    const direction = delta[event.key]
    const base = cropBase()
    if (!direction || !base || !cropSource.value) return
    event.preventDefault()
    record(props.selected, graphicLayoutSnapshot(base.position, base.size, base.crop))
    const step = event.shiftKey ? 10 : 2
    const next = graphicCropFromHandle(
        base.crop,
        [direction[0] * step, direction[1] * step],
        cropScaleOf(base),
        cropSource.value,
        mode,
        undefined,
    )
    emitCropLayout(cropPatch(next, base, mode))
}

function move(event: PointerEvent) {
    const bounds = surface.value?.getBoundingClientRect()
    const cropDrag = cropping.value
    if (cropDrag && cropDrag.pointer === event.pointerId && bounds?.width && bounds.height && cropSource.value) {
        if (!cropDrag.recorded) {
            record(
                props.selected,
                graphicLayoutSnapshot(cropDrag.base.position, cropDrag.base.size, cropDrag.base.crop),
            )
            cropDrag.recorded = true
        }
        const [kx, ky] = cropScaleOf(cropDrag.base)
        const next = graphicCropFromHandle(
            cropDrag.base.crop, // always computed from the gesture start, so rounding can't accumulate
            [event.clientX - cropDrag.x, event.clientY - cropDrag.y],
            [kx / previewScale.value, ky / previewScale.value],
            cropSource.value,
            cropDrag.mode,
            undefined,
        )
        emitCropLayout(cropPatch(next, cropDrag.base, cropDrag.mode))
        return
    }
    const drag = dragging.value
    if (!drag || drag.pointer !== event.pointerId || !bounds?.width || !bounds.height) return
    const delta: Pair = [event.clientX - drag.x, event.clientY - drag.y]
    const preview: Pair = [bounds.width, bounds.height]
    if (!drag.recorded) {
        record(props.selected, graphicLayoutSnapshot(drag.origin, drag.size, drag.crop))
        drag.recorded = true
    }
    if (drag.mode !== 'move') {
        const resized = graphicResizeFromHandle(
            drag.origin,
            drag.size,
            delta,
            props.canvas,
            preview,
            drag.aspect,
            drag.mode,
            event.shiftKey,
        )
        const snapped = graphicSnapResize(resized, drag.mode, props.canvas, preview, peers.value)
        guides.value = snapped.guides
        emitLayout({
            position: snapped.position,
            size: snapped.size,
            handle: drag.mode,
        })
        if (!isHtml.value && drag.crop) emitLayout({ crop: drag.crop })
    } else {
        const snapped = graphicSnapPosition(
            graphicDragPosition(drag.origin, delta, props.canvas, preview),
            drag.size,
            props.canvas,
            preview,
            peers.value,
        )
        guides.value = snapped.guides
        emitLayout({ position: snapped.position })
    }
}

function endDrag() {
    dragging.value = undefined
    cropping.value = undefined
    guides.value = []
}

function key(event: KeyboardEvent, mode: Mode = 'move') {
    const delta: Record<string, Pair> = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] }
    const direction = delta[event.key]
    if (!direction) return
    event.preventDefault()
    const step = event.shiftKey ? 10 : 2
    if (mode !== 'move' && canResize.value) {
        record(props.selected, graphicLayoutSnapshot(position.value, dimensions.value, cropValue.value))
        const keepCrop = !isHtml.value && cropValue.value ? ([...cropValue.value] as Crop) : null
        const resized = graphicResizeFromHandle(
            [...position.value],
            dimensions.value!,
            [direction[0] * step, direction[1] * step],
            props.canvas,
            props.canvas,
            aspect.value!,
            mode,
            event.shiftKey,
        )
        const snapped = graphicSnapResize(resized, mode, props.canvas, props.canvas, peers.value)
        guides.value = snapped.guides
        emitLayout({ position: snapped.position, size: snapped.size, handle: mode })
        if (keepCrop) emitLayout({ crop: keepCrop })
    } else if (mode === 'move') {
        record(props.selected, graphicLayoutSnapshot(position.value, dimensions.value, cropValue.value))
        emitLayout({ position: [position.value[0] + direction[0] * step, position.value[1] + direction[1] * step] })
    }
}

function fit() {
    if (!canFit.value) return
    record(props.selected, graphicLayoutSnapshot(position.value, dimensions.value, cropValue.value))
    const size = graphicFitSize(aspect.value!, props.canvas)
    const fitted = [0, 1].map((axis) => {
        const value = Number.isFinite(position.value[axis]) ? position.value[axis] : 0
        return Math.round(Math.max(0, Math.min(props.canvas[axis] - size[axis], value)) / 2) * 2
    }) as Pair
    emitLayout({ size, position: fitted })
}

function center() {
    const currentSize = dimensions.value
    if (!positiveSize(currentSize)) return
    record(props.selected, graphicLayoutSnapshot(position.value, dimensions.value, cropValue.value))
    const size = graphicFitSize(currentSize, props.canvas)
    const next = [0, 1].map((axis) => Math.round(Math.max(0, props.canvas[axis] - size[axis]) / 4) * 2) as Pair
    emitLayout({ position: next })
}

function initialCrop(): Crop {
    return fullGraphicCrop(cropSource.value!)
}

function setTool(next: Tool) {
    if (!current.value || (next === 'crop' && !canCrop.value)) return
    tool.value = next
    if (next === 'crop' && !cropValue.value) {
        record(props.selected, graphicLayoutSnapshot(position.value, dimensions.value, cropValue.value))
        emitLayout({ crop: initialCrop() })
    }
}

function toggleCrop() {
    tool.value = tool.value === 'crop' ? 'move' : 'crop'
    if (tool.value === 'crop') setTool('crop')
}

function fillCrop() {
    const base = cropBase()
    if (canCrop.value && base) {
        record(props.selected, graphicLayoutSnapshot(base.position, base.size, base.crop))
        emitCropLayout(cropPatch(initialCrop(), base))
    }
}
</script>

<template>
    <div class="min-w-0">
        <div class="flex flex-wrap items-center gap-1 mb-1">
            <p class="text-sm font-semibold mr-auto">
                {{ t('graphicsCanvas.title') }} · {{ canvas[0] }} × {{ canvas[1] }}
            </p>
            <template v-if="current">
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :class="tool === 'move' ? 'btn-primary' : ''"
                    :title="t('graphicsCanvas.move')"
                    :aria-label="t('graphicsCanvas.move')"
                    :aria-pressed="tool === 'move'"
                    @click="setTool('move')"
                >
                    <i class="bi-cursor" aria-hidden="true" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :class="tool === 'resize' ? 'btn-primary' : ''"
                    :title="t('graphicsCanvas.resize')"
                    :aria-label="t('graphicsCanvas.resize')"
                    :aria-pressed="tool === 'resize'"
                    @click="setTool('resize')"
                >
                    <i class="bi-arrows-angle-expand" aria-hidden="true" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :class="tool === 'crop' ? 'btn-primary' : ''"
                    :disabled="!canCrop"
                    :title="t('graphicsCanvas.crop')"
                    :aria-label="t('graphicsCanvas.crop')"
                    :aria-pressed="tool === 'crop'"
                    @click="toggleCrop"
                >
                    <i class="bi-crop" aria-hidden="true" />
                </button>
                <button
                    v-if="tool === 'crop'"
                    type="button"
                    class="btn btn-xs btn-square"
                    :disabled="!canCrop"
                    :title="t('graphicsCanvas.fullCrop')"
                    :aria-label="t('graphicsCanvas.fullCrop')"
                    @click="fillCrop"
                >
                    <i class="bi-arrows-expand" aria-hidden="true" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :disabled="!canUndo"
                    :title="t('graphicsCanvas.undo')"
                    :aria-label="t('graphicsCanvas.undo')"
                    @click="undo"
                >
                    <i class="bi-arrow-counterclockwise" aria-hidden="true" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :disabled="!canFit"
                    :title="t('graphicsCanvas.fit')"
                    :aria-label="t('graphicsCanvas.fit')"
                    @click="fit"
                >
                    <i class="bi-arrows-fullscreen" aria-hidden="true" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :disabled="!positiveSize(dimensions)"
                    :title="t('graphicsCanvas.center')"
                    :aria-label="t('graphicsCanvas.center')"
                    @click="center"
                >
                    <i class="bi-crosshair" aria-hidden="true" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :title="t('graphicsCanvas.edit')"
                    :aria-label="t('graphicsCanvas.edit')"
                    @click="emit('edit', current.layer)"
                >
                    <i class="bi-pencil" aria-hidden="true" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :class="canvasHidden.has(current.layer) ? 'btn-warning' : ''"
                    :title="
                        canvasHidden.has(current.layer)
                            ? t('graphicsCanvas.showInCanvas')
                            : t('graphicsCanvas.hideInCanvas')
                    "
                    :aria-label="
                        canvasHidden.has(current.layer)
                            ? t('graphicsCanvas.showInCanvas')
                            : t('graphicsCanvas.hideInCanvas')
                    "
                    @click="toggleCanvasHidden(current.layer)"
                >
                    <i
                        class="bi-eye-slash"
                        :class="canvasHidden.has(current.layer) ? '' : 'opacity-60'"
                        aria-hidden="true"
                    />
                </button>
            </template>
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
                    v-for="layer in drawnLayers"
                    :key="layer.layer"
                    :channel="channel"
                    :layer="layer"
                    :canvas="canvas"
                    :preview-scale="previewScale"
                    :selected="layer.layer === selected"
                    @select="emit('select', layer.layer)"
                    @measure="onMeasure(layer, $event)"
                />
            </div>
            <button
                v-if="current && dimensions && tool !== 'crop'"
                type="button"
                class="absolute z-10 border border-info p-0 bg-transparent"
                :class="[tool === 'move' ? 'cursor-move' : 'cursor-default', { 'border-dashed': selection?.compact }]"
                :style="selectionStyle"
                :aria-label="t('graphicsCanvas.move')"
                @pointerdown="down"
                @keydown="key"
            />
            <div
                v-for="guide in verticalGuides"
                :key="guide.position"
                class="absolute inset-y-0 border-l border-info pointer-events-none z-20"
                :style="{ left: `${(guide.position / canvas[0]) * 100}%` }"
                aria-hidden="true"
            />
            <div
                v-for="guide in horizontalGuides"
                :key="guide.position"
                class="absolute inset-x-0 border-t border-info pointer-events-none z-20"
                :style="{ top: `${(guide.position / canvas[1]) * 100}%` }"
                aria-hidden="true"
            />
            <template v-if="current && canResize && tool === 'resize'">
                <button
                    v-for="handle in resizeHandles"
                    :key="handle.mode"
                    type="button"
                    class="absolute z-20 border border-info bg-base-100 -translate-x-1/2 -translate-y-1/2"
                    :class="[handle.cursor, handle.size]"
                    :style="handleStyles[handle.mode]"
                    :aria-label="t('graphicsCanvas.resize')"
                    :title="t('graphicsCanvas.resize')"
                    @pointerdown.stop="down($event, handle.mode)"
                    @keydown="key($event, handle.mode)"
                />
            </template>
            <template v-if="tool === 'crop' && cropValue && cropSource">
                <button
                    type="button"
                    class="absolute z-30 border-2 border-warning bg-warning/10 p-0 cursor-move"
                    :style="style"
                    :aria-label="t('graphicsCanvas.crop')"
                    @pointerdown.stop="cropDown($event, 'move')"
                    @keydown="cropKey($event, 'move')"
                />
                <button
                    v-for="handle in cropHandles"
                    :key="handle.mode"
                    type="button"
                    class="absolute z-40 border border-warning bg-base-100 -translate-x-1/2 -translate-y-1/2"
                    :class="[handle.cursor, handle.size]"
                    :style="cropHandleStyles[cropHandleKey(handle.mode)]"
                    :aria-label="t('graphicsCanvas.crop')"
                    :title="t('graphicsCanvas.crop')"
                    @pointerdown.stop="cropDown($event, handle.mode)"
                    @keydown="cropKey($event, handle.mode)"
                />
            </template>
            <p v-if="!layers.length" class="absolute inset-0 flex items-center justify-center text-sm opacity-60">
                {{ t('graphicsPage.noLayers') }}
            </p>
        </div>
        <p class="text-xs text-base-content/70 mt-1">
            {{ t('graphicsCanvas.help') }} {{ t('graphicsCanvas.toolbarHelp') }}
        </p>
        <p v-if="selection?.compact" class="text-xs text-base-content/70">{{ t('graphicsCanvas.compact') }}</p>
    </div>
</template>
