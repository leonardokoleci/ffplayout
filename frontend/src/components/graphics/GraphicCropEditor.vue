<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useElementSize } from '@vueuse/core'
import { useI18n } from 'vue-i18n'
import { createFilePreviewUrl } from '@/composables/fileAccess'

/** Source preview with a draggable/resizable crop rectangle; values stay in sync with the numeric fields. */
const crop = defineModel<[number, number, number, number]>()
const props = defineProps<{
    channel: number
    source: string
    sourceSize: [number, number]
    isHtml?: boolean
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
    mode: 'move' | 'resize'
}>()
const previewScale = computed(() =>
    props.isHtml && previewWidth.value > 0 ? previewWidth.value / props.sourceSize[0] : 0,
)
const isVideo = computed(() => !/\.(png|gif|jpe?g|webp|bmp|tiff?|avif|ico)$/i.test(props.source))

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
const handleStyle = computed(() => ({
    left: `${((crop.value![0] + crop.value![2]) / props.sourceSize[0]) * 100}%`,
    top: `${((crop.value![1] + crop.value![3]) / props.sourceSize[1]) * 100}%`,
}))
const boxStyle = computed(() => ({
    aspectRatio: `${props.sourceSize[0]} / ${props.sourceSize[1]}`,
    maxWidth: `${Math.min(448, Math.max(128, 288 * (props.sourceSize[0] / props.sourceSize[1])))}px`,
}))

/** Round to whole pixels, keep the region even-sized and inside the source. */
function clampCrop(value: [number, number, number, number]): [number, number, number, number] {
    const [sourceWidth, sourceHeight] = props.sourceSize
    const width = Math.min(Math.max(2, Math.floor(sourceWidth / 2) * 2), Math.max(2, Math.round(value[2] / 2) * 2))
    const height = Math.min(Math.max(2, Math.floor(sourceHeight / 2) * 2), Math.max(2, Math.round(value[3] / 2) * 2))
    const x = Math.max(0, Math.min(Math.round(value[0]), sourceWidth - width))
    const y = Math.max(0, Math.min(Math.round(value[1]), sourceHeight - height))

    return [x, y, width, height]
}

function down(event: PointerEvent, mode: 'move' | 'resize') {
    if (event.button !== 0 || !crop.value) return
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
    const scaleX = props.sourceSize[0] / bounds.width
    const scaleY = props.sourceSize[1] / bounds.height
    const next = [...drag.origin] as [number, number, number, number]
    if (drag.mode === 'move') {
        next[0] = drag.origin[0] + (event.clientX - drag.x) * scaleX
        next[1] = drag.origin[1] + (event.clientY - drag.y) * scaleY
    } else {
        next[2] = drag.origin[2] + (event.clientX - drag.x) * scaleX
        next[3] = drag.origin[3] + (event.clientY - drag.y) * scaleY
    }
    crop.value = clampCrop(next)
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
                type="button"
                class="absolute border border-info cursor-move p-0 bg-transparent"
                :style="rectStyle"
                :aria-label="t('graphicsCanvas.move')"
                @pointerdown="down($event, 'move')"
            />
            <button
                type="button"
                class="absolute z-10 w-4 h-4 border border-info bg-base-100 cursor-nwse-resize flex items-center justify-center -translate-x-full -translate-y-full"
                :style="handleStyle"
                :aria-label="t('graphicsEditor.crop')"
                :title="t('graphicsEditor.crop')"
                @pointerdown.stop="down($event, 'resize')"
            >
                <i class="bi-arrows-angle-expand text-xs" aria-hidden="true" />
            </button>
        </div>
        <p class="text-xs text-base-content/70 mt-1">{{ t('graphicsEditor.cropHelp') }}</p>
    </div>
</template>
