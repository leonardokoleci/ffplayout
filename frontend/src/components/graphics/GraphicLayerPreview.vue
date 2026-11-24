<script setup lang="ts">
import { computed, ref, unref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useGraphicMetadata } from '@/composables/graphicMetadata'
import { createFilePreviewUrl } from '@/composables/fileAccess'
import type { ManualGraphicLayer } from '@/composables/manualGraphics'

/** One layer drawn inside the shared stage. Clicking it selects the layer. */
const props = defineProps<{
    channel: number
    layer: ManualGraphicLayer
    canvas: [number, number]
    previewScale: number
    selected?: boolean
}>()
const emit = defineEmits<{ select: [] }>()
const { t } = useI18n()

const url = ref('')
const failed = ref(false)
const source = computed(() => props.layer.settings?.source?.trim() ?? '')
const meta = useGraphicMetadata(
    () => props.channel,
    () => source.value,
)
const isHtml = computed(() => /^https?:\/\//i.test(source.value) || /\.html?$/i.test(source.value))
const isVideo = computed(() => !isHtml.value && !/\.(png|gif|jpe?g|webp|bmp|tiff?|avif|ico)$/i.test(source.value))
const crop = computed(() => props.layer.settings?.crop)
/** Without an explicit size, the prepared surface is the cropped region at native resolution. */
const dimensions = computed<[number, number] | undefined>(() => {
    const size = props.layer.settings?.size
    if (crop.value) return [crop.value[2], crop.value[3]]
    if (isHtml.value) return size ?? ([1280, 720] as [number, number])
    if (size) return size
    const info = unref(meta) as { width?: number; height?: number } | undefined
    if (info?.width && info?.height) return [info.width, info.height]

    return undefined
})
/** With a crop the media element shows the source region that the surface displays. */
const contentStyle = computed(() => {
    const region = crop.value
    if (!region) return undefined
    if (isHtml.value) {
        const viewport = props.layer.settings?.size ?? ([1280, 720] as [number, number])
        const scale = props.previewScale

        return {
            width: `${viewport[0]}px`,
            height: `${viewport[1]}px`,
            left: `${-region[0] * scale}px`,
            top: `${-region[1] * scale}px`,
            transform: `scale(${scale})`,
            transformOrigin: '0 0',
        }
    }
    const info = unref(meta) as { width?: number; height?: number } | undefined
    if (!info?.width || !info?.height) return undefined

    return {
        left: `${(-region[0] / region[2]) * 100}%`,
        top: `${(-region[1] / region[3]) * 100}%`,
        width: `${(info.width / region[2]) * 100}%`,
        height: `${(info.height / region[3]) * 100}%`,
    }
})
const position = computed(() => props.layer.settings?.position ?? [0, 0])
const style = computed(() => ({
    left: `${(position.value[0] / props.canvas[0]) * 100}%`,
    top: `${(position.value[1] / props.canvas[1]) * 100}%`,
    width: `${((dimensions.value?.[0] ?? 100) / props.canvas[0]) * 100}%`,
    height: `${((dimensions.value?.[1] ?? 100) / props.canvas[1]) * 100}%`,
    zIndex: props.layer.settings?.z_index ?? 0,
}))
// Layers that are not on air are drawn fainter, so live and merely saved layers can be told apart.
const opacity = computed(
    () => (props.layer.settings?.opacity ?? 1) * (props.layer.running && props.layer.visible ? 1 : 0.45),
)
const label = computed(() => props.layer.name || t('graphicsPage.unnamedLayer', { id: props.layer.layer }))

// Watch a primitive key: the layer objects are replaced on every status poll, and a changing
// array/object getter result would reset the URL (and reload the iframe) each time.
watch(
    () => `${props.channel}\u0000${source.value}`,
    async (_, __, onCleanup) => {
        let cancelled = false
        onCleanup(() => (cancelled = true))
        const target = source.value
        url.value = ''
        failed.value = false
        if (!target) return
        try {
            const preview = /^https?:\/\//i.test(target) ? target : await createFilePreviewUrl(props.channel, target)
            if (!cancelled) url.value = preview
        } catch {
            if (!cancelled) failed.value = true
        }
    },
    { immediate: true },
)
</script>

<template>
    <div v-if="source && dimensions" class="absolute pointer-events-none overflow-hidden" :style="style">
        <iframe
            v-if="isHtml && url && !failed && previewScale > 0"
            :src="url"
            scrolling="no"
            tabindex="-1"
            sandbox="allow-scripts allow-same-origin allow-forms allow-popups"
            class="absolute top-0 left-0 border-0 bg-transparent"
            :style="[
                contentStyle ?? { width: `${dimensions[0]}px`, height: `${dimensions[1]}px` },
                { transform: `scale(${previewScale})`, transformOrigin: '0 0', opacity },
            ]"
        />
        <video
            v-else-if="url && isVideo && !failed"
            :src="url"
            autoplay
            muted
            loop
            playsinline
            class="pointer-events-none"
            :class="contentStyle ? 'absolute' : 'w-full h-full'"
            :style="[contentStyle, { opacity }]"
            @error="failed = true"
        />
        <img
            v-else-if="url && !isVideo && !isHtml && !failed"
            :src="url"
            alt=""
            draggable="false"
            class="pointer-events-none"
            :class="contentStyle ? 'absolute' : 'w-full h-full'"
            :style="[contentStyle, { opacity }]"
            @error="failed = true"
        />
        <span class="absolute inset-0 border border-dashed border-base-content/30" />
        <span
            class="absolute top-0 left-0 px-1 text-[10px] leading-4 max-w-full truncate border border-base-content/30"
            :class="selected ? 'bg-info text-info-content' : 'bg-base-100/80 text-base-content/80'"
        >
            {{ label }}
        </span>
        <button
            type="button"
            tabindex="-1"
            class="absolute inset-0 w-full h-full p-0 bg-transparent cursor-pointer pointer-events-auto"
            :aria-label="label"
            @click="emit('select')"
        />
    </div>
</template>
