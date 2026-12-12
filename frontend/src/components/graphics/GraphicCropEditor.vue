<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useElementSize } from '@vueuse/core'
import { useI18n } from 'vue-i18n'
import { createFilePreviewUrl } from '@/composables/fileAccess'
import {
    clampGraphicCrop,
    graphicCropFromHandle,
    graphicSourceIsVideo,
    grownHtmlViewport,
    type GraphicCropHandle,
} from '@/composables/playlistGraphics'

/** Source preview with a draggable/resizable crop rectangle; values stay in sync with the numeric fields. */
type Pair = [number, number]
type ResizeHandle = Exclude<GraphicCropHandle, 'move'>

const crop = defineModel<[number, number, number, number]>()
const emit = defineEmits<{ growViewport: [size: Pair] }>()
const props = defineProps<{
    channel: number
    source: string
    sourceSize: [number, number]
    isHtml?: boolean
    aspect?: [number, number]
    disabled?: boolean
}>()
const { t } = useI18n()
const surface = ref<HTMLElement>()
const { width: previewWidth } = useElementSize(surface)
const url = ref('')
const failed = ref(false)
const dragging = ref<{
    pointer: number
    x: number
    y: number
    origin: [number, number, number, number]
    mode: GraphicCropHandle
}>()
const previewScale = computed(() =>
    props.isHtml && previewWidth.value > 0 ? previewWidth.value / props.sourceSize[0] : 0,
)
const isVideo = computed(() => graphicSourceIsVideo(props.source))

watch(
    () => `${props.channel}\u0000${props.source}`,
    async (_, __, onCleanup) => {
        let cancelled = false
        onCleanup(() => (cancelled = true))
        url.value = ''
        failed.value = false
        if (!props.source) return
        try {
            const preview =
                props.isHtml && /^https?:\/\//i.test(props.source.trim())
                    ? props.source.trim()
                    : await createFilePreviewUrl(props.channel, props.source)
            if (!cancelled) url.value = preview
        } catch {
            if (!cancelled) failed.value = true
        }
    },
    { immediate: true },
)

const rectStyle = computed(() => ({
    left: `${(crop.value![0] / props.sourceSize[0]) * 100}%`,
    top: `${(crop.value![1] / props.sourceSize[1]) * 100}%`,
    width: `${(crop.value![2] / props.sourceSize[0]) * 100}%`,
    height: `${(crop.value![3] / props.sourceSize[1]) * 100}%`,
}))
const handleStyles = computed<Record<ResizeHandle, { left: string; top: string }>>(() => {
    const [x, y, width, height] = crop.value!
    const percentX = (value: number) => `${(value / props.sourceSize[0]) * 100}%`
    const percentY = (value: number) => `${(value / props.sourceSize[1]) * 100}%`
    return {
        'resize-tl': { left: percentX(x), top: percentY(y) },
        'resize-t': { left: percentX(x + width / 2), top: percentY(y) },
        'resize-tr': { left: percentX(x + width), top: percentY(y) },
        'resize-r': { left: percentX(x + width), top: percentY(y + height / 2) },
        'resize-br': { left: percentX(x + width), top: percentY(y + height) },
        'resize-b': { left: percentX(x + width / 2), top: percentY(y + height) },
        'resize-bl': { left: percentX(x), top: percentY(y + height) },
        'resize-l': { left: percentX(x), top: percentY(y + height / 2) },
    }
})
const boxStyle = computed(() => ({
    aspectRatio: `${props.sourceSize[0]} / ${props.sourceSize[1]}`,
    maxWidth: `${Math.min(448, Math.max(128, 288 * (props.sourceSize[0] / props.sourceSize[1])))}px`,
}))
const handles: { mode: ResizeHandle; cursor: string; size: string }[] = [
    { mode: 'resize-tl', cursor: 'cursor-nwse-resize', size: 'w-3 h-3' },
    { mode: 'resize-t', cursor: 'cursor-ns-resize', size: 'w-3 h-2' },
    { mode: 'resize-tr', cursor: 'cursor-nesw-resize', size: 'w-3 h-3' },
    { mode: 'resize-r', cursor: 'cursor-ew-resize', size: 'w-2 h-3' },
    { mode: 'resize-br', cursor: 'cursor-nwse-resize', size: 'w-3 h-3' },
    { mode: 'resize-b', cursor: 'cursor-ns-resize', size: 'w-3 h-2' },
    { mode: 'resize-bl', cursor: 'cursor-nesw-resize', size: 'w-3 h-3' },
    { mode: 'resize-l', cursor: 'cursor-ew-resize', size: 'w-2 h-3' },
]

function down(event: PointerEvent, mode: GraphicCropHandle) {
    if (props.disabled || event.button !== 0 || !crop.value) return
    dragging.value = {
        pointer: event.pointerId,
        x: event.clientX,
        y: event.clientY,
        origin: [...crop.value],
        mode,
    }
    surface.value?.setPointerCapture(event.pointerId)
    event.preventDefault()
}

function move(event: PointerEvent) {
    const drag = dragging.value
    const bounds = surface.value?.getBoundingClientRect()
    if (!drag || drag.pointer !== event.pointerId || !bounds?.width || !bounds.height) return
    const scale: Pair = [props.sourceSize[0] / bounds.width, props.sourceSize[1] / bounds.height]
    const delta: Pair = [event.clientX - drag.x, event.clientY - drag.y]
    if (!props.isHtml) {
        crop.value = graphicCropFromHandle(drag.origin, delta, scale, props.sourceSize, drag.mode, props.aspect)
        return
    }
    const desired = graphicCropFromHandle(drag.origin, delta, scale, [8192, 8192], drag.mode)
    const grown = grownHtmlViewport(desired, props.sourceSize)
    if (grown[0] !== props.sourceSize[0] || grown[1] !== props.sourceSize[1]) emit('growViewport', grown)
    crop.value = clampGraphicCrop(desired, grown)
}

function endDrag() {
    dragging.value = undefined
}
</script>

<template>
    <div class="min-w-0">
        <div
            ref="surface"
            class="relative overflow-hidden bg-base-300 border border-base-content/30 rounded-sm touch-none select-none"
            :style="boxStyle"
            @pointermove="move"
            @pointerup="endDrag"
            @pointercancel="endDrag"
            @lostpointercapture="endDrag"
        >
            <iframe
                v-if="isHtml && url && !failed && previewScale > 0"
                :src="url"
                scrolling="no"
                tabindex="-1"
                sandbox="allow-scripts allow-same-origin allow-forms allow-popups"
                class="absolute top-0 left-0 border-0 bg-transparent"
                :style="{
                    width: `${sourceSize[0]}px`,
                    height: `${sourceSize[1]}px`,
                    transform: `scale(${previewScale})`,
                    transformOrigin: '0 0',
                }"
            />
            <video
                v-else-if="url && !isHtml && isVideo && !failed"
                :src="url"
                autoplay
                muted
                loop
                playsinline
                class="absolute inset-0 w-full h-full"
                @error="failed = true"
            />
            <img
                v-else-if="url && !isHtml && !failed"
                :src="url"
                alt=""
                draggable="false"
                class="absolute inset-0 w-full h-full"
                @error="failed = true"
            />
            <span v-else class="absolute inset-0 flex items-center justify-center text-xs">
                {{ t('graphicsCanvas.placeholder') }}
            </span>
            <button
                v-if="crop"
                type="button"
                class="absolute border border-info cursor-move p-0 bg-transparent"
                :style="rectStyle"
                :aria-label="t('graphicsCanvas.move')"
                :disabled="disabled"
                @pointerdown="down($event, 'move')"
            />
            <template v-if="crop">
                <button
                    v-for="handle in handles"
                    :key="handle.mode"
                    type="button"
                    class="absolute z-10 border border-info bg-base-100 -translate-x-1/2 -translate-y-1/2"
                    :class="[handle.cursor, handle.size]"
                    :style="handleStyles[handle.mode]"
                    :aria-label="t('graphicsEditor.crop')"
                    :title="t('graphicsEditor.crop')"
                    :disabled="disabled"
                    @pointerdown.stop="down($event, handle.mode)"
                />
            </template>
        </div>
        <p class="text-xs text-base-content/70 mt-1">{{ t('graphicsEditor.cropHelp') }}</p>
    </div>
</template>
