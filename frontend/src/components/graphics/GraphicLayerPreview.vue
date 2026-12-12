<script setup lang="ts">
import { computed, nextTick, ref, unref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useGraphicMetadata } from '@/composables/graphicMetadata'
import { createFilePreviewUrl } from '@/composables/fileAccess'
import { graphicSourceIsHtml, graphicSourceIsText, graphicSourceIsVideo } from '@/composables/playlistGraphics'
import type { ManualGraphicLayer } from '@/composables/manualGraphics'

/** One layer drawn inside the shared stage. Clicking it selects the layer. */
const props = defineProps<{
    channel: number
    layer: ManualGraphicLayer
    canvas: [number, number]
    previewScale: number
    selected?: boolean
}>()
const emit = defineEmits<{ select: []; measure: [size: [number, number]] }>()
const { t } = useI18n()

const url = ref('')
const failed = ref(false)
let lastTokenRefresh = 0
/** Native size reported by the browser once the image/video has loaded. */
const natural = ref<[number, number]>()
const source = computed(() => props.layer.settings?.source?.trim() ?? '')
const meta = useGraphicMetadata(
    () => props.channel,
    () => source.value,
)
const isHtml = computed(() => graphicSourceIsHtml(source.value))
const isVideo = computed(() => graphicSourceIsVideo(source.value))
const isText = computed(() => graphicSourceIsText(source.value))
const textSettings = computed(() => props.layer.settings?.text)
const textElement = ref<HTMLElement>()
const textWeight = computed(() => {
    const weight = textSettings.value?.font_weight
    return weight === 'bold' ? 700 : weight === 'semibold' ? 600 : 400
})
/** Program-pixel styles for the rasterized text, scaled to the stage preview. */
const textStyle = computed(() => {
    const settings = textSettings.value
    if (!settings) return undefined
    const scale = props.previewScale
    const lineHeight = settings.font_size + Math.max(0, settings.line_spacing)
    const background = settings.background

    return {
        fontFamily: settings.font_family ? `"${settings.font_family}", sans-serif` : 'sans-serif',
        fontWeight: textWeight.value,
        fontSize: `${settings.font_size * scale}px`,
        lineHeight: `${lineHeight * scale}px`,
        color: settings.text_color,
        padding: background ? `${background.padding * scale}px` : undefined,
        backgroundColor: background ? background.color : undefined,
        whiteSpace: 'pre' as const,
        display: 'inline-block' as const,
    }
})
const textOpacity = computed(() => {
    const settings = textSettings.value
    if (!settings) return 1
    return settings.text_opacity * (settings.background?.opacity ?? 1)
})
const textContent = computed(() => textSettings.value?.text ?? '')
const textScroll = computed(() => textSettings.value?.scroll)
const scrollVertical = computed(() => textScroll.value?.direction === 'up' || textScroll.value?.direction === 'down')
const scrollPositive = computed(
    () => textScroll.value?.direction === 'left_to_right' || textScroll.value?.direction === 'down',
)
/** An explicit size is the visible window; without one the canvas is the window. */
const boxSize = computed(() => props.layer.settings?.size)
const scrollWindow = computed<number | undefined>(() => {
    const scroll = textScroll.value
    if (!scroll || scroll.direction === 'none') return undefined
    if (boxSize.value) return scrollVertical.value ? boxSize.value[1] : boxSize.value[0]

    return scrollVertical.value ? props.canvas[1] : props.canvas[0]
})
/** Canvas-wide scrolling starts at an off-canvas edge; mirror that here. */
const scrollStart = computed<number | undefined>(() => {
    const scroll = textScroll.value
    if (!scroll || scroll.direction === 'none' || !natural.value || boxSize.value) return undefined
    const size = scrollVertical.value ? natural.value[1] : natural.value[0]

    return scrollPositive.value ? -size : (scrollWindow.value ?? 0)
})
const position = computed<[number, number]>(() => {
    const base = props.layer.settings?.position ?? [0, 0]
    const start = scrollStart.value
    if (start === undefined) return base

    return scrollVertical.value ? [base[0], start] : [start, base[1]]
})
/** Endless marquee preview; the engine runs the same linear pass on program time. */
const textMarquee = computed(() => {
    const scroll = textScroll.value
    if (!scroll || scroll.direction === 'none' || !natural.value) return undefined
    const scale = props.previewScale
    if (!(scale > 0)) return undefined
    const window = scrollWindow.value
    if (window === undefined) return undefined
    const textSize = scrollVertical.value ? natural.value[1] : natural.value[0]
    const travel = window + textSize
    if (!(travel > 0)) return undefined
    const startOffset = (scrollPositive.value ? -textSize : window) * scale
    const shift = (scrollPositive.value ? travel : -travel) * scale

    return {
        [scrollVertical.value ? 'top' : 'left']: `${startOffset}px`,
        '--marquee-shift': `${shift}px`,
        animation: `graphic-marquee${scrollVertical.value ? '-v' : ''} ${
            travel / Math.max(1, scroll.speed)
        }s linear infinite`,
    }
})
const crop = computed(() => props.layer.settings?.crop)
/** Backend metadata first, then what the browser measured. Never guessed from the crop. */
const nativeSize = computed<[number, number] | undefined>(() => {
    const info = unref(meta) as { width?: number; height?: number } | undefined
    if (info?.width && info?.height) return [info.width, info.height]
    return natural.value
})
/** Without an explicit size, the prepared surface is the cropped region at native resolution. */
const dimensions = computed<[number, number] | undefined>(() => {
    const size = props.layer.settings?.size
    if (crop.value && !isHtml.value && size) return size
    if (crop.value) return [crop.value[2], crop.value[3]]
    if (isHtml.value) return size ?? ([1280, 720] as [number, number])
    if (size) return size
    if (nativeSize.value) return nativeSize.value

    return [...props.canvas] as [number, number]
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
    // Native size is required to place the crop; until it is known, show the media uncropped.
    const sourceSize = nativeSize.value
    if (!sourceSize) return undefined

    // Tailwind preflight caps img/video at max-width: 100%, which squeezes an oversized crop window.
    return {
        maxWidth: 'none',
        maxHeight: 'none',
        left: `${(-region[0] / region[2]) * 100}%`,
        top: `${(-region[1] / region[3]) * 100}%`,
        width: `${(sourceSize[0] / region[2]) * 100}%`,
        height: `${(sourceSize[1] / region[3]) * 100}%`,
    }
})
const style = computed(() => ({
    left: `${(position.value[0] / props.canvas[0]) * 100}%`,
    top: `${(position.value[1] / props.canvas[1]) * 100}%`,
    width: `${((dimensions.value?.[0] ?? 100) / props.canvas[0]) * 100}%`,
    height: `${((dimensions.value?.[1] ?? 100) / props.canvas[1]) * 100}%`,
    zIndex: props.layer.settings?.z_index ?? 0,
    opacity: fade.value,
}))
// Layers that are not on air are drawn fainter, so live and merely saved layers can be told apart.
// `active` reflects the runtime; a saved/stopped layer that the engine is not rendering fades too.
// The fade applies to the whole container, so every inner element dims with it.
const fade = computed(() => (props.layer.running && props.layer.visible && props.layer.active !== false ? 1 : 0.45))
const opacity = computed(() => props.layer.settings?.opacity ?? 1)
const label = computed(() => props.layer.name || t('graphicsPage.unnamedLayer', { id: props.layer.layer }))
const loop = computed(() => {
    const value = props.layer.settings?.source_repeat
    return value == null || value === 'forever' || Number(value) > 1
})

function measured(width: number, height: number) {
    if (!(width > 0 && height > 0)) return
    const prev = natural.value
    if (prev && prev[0] === width && prev[1] === height) return
    natural.value = [width, height]
    emit('measure', [width, height])
}

function measureText() {
    const element = textElement.value
    if (!element) return
    const scale = props.previewScale
    if (!(scale > 0)) return
    const width = Math.round(element.offsetWidth / scale)
    const height = Math.round(element.offsetHeight / scale)
    measured(width, height)
}

function onImageLoad(event: Event) {
    const el = event.target as HTMLImageElement
    measured(el.naturalWidth, el.naturalHeight)
}

function onVideoLoad(event: Event) {
    const el = event.target as HTMLVideoElement
    measured(el.videoWidth, el.videoHeight)
}

// Watch a primitive key: the layer objects are replaced on every status poll, and a changing
// array/object getter result would reset the URL (and reload the iframe) each time.
let generation = 0

async function loadPreview(target: string, id: number) {
    try {
        const preview = /^https?:\/\//i.test(target) ? target : await createFilePreviewUrl(props.channel, target)
        if (id === generation) url.value = preview
    } catch {
        if (id === generation) failed.value = true
    }
}

watch(
    () => `${props.channel}\u0000${source.value}`,
    () => {
        generation += 1
        const id = generation
        const target = source.value
        url.value = ''
        failed.value = false
        lastTokenRefresh = 0
        natural.value = undefined
        if (isText.value) return
        if (target) void loadPreview(target, id)
    },
    { immediate: true },
)

watch(
    [textContent, textSettings, () => props.previewScale],
    () => {
        if (!isText.value) return
        void nextTick(measureText)
    },
    { immediate: true },
)

function retryPreview() {
    const now = Date.now()

    if (now - lastTokenRefresh < 1000) {
        failed.value = true
        return
    }

    lastTokenRefresh = now
    const target = source.value
    if (!target) return
    generation += 1
    failed.value = false
    void loadPreview(target, generation)
}
</script>

<template>
    <div v-if="source && dimensions" class="absolute pointer-events-none" :style="style">
        <div class="absolute inset-0" :class="textMarquee && !boxSize ? '' : 'overflow-hidden'">
            <span
                v-if="isText && textStyle"
                ref="textElement"
                class="absolute top-0 left-0"
                :style="[textStyle, textMarquee, { opacity: textOpacity }]"
                >{{ textContent }}</span
            >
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
                :loop="loop"
                playsinline
                class="pointer-events-none"
                :class="contentStyle ? 'absolute' : 'w-full h-full'"
                :style="[contentStyle, { opacity }]"
                @loadedmetadata="onVideoLoad"
                @error="retryPreview"
            />
            <img
                v-else-if="url && !isVideo && !isHtml && !failed"
                :src="url"
                alt=""
                draggable="false"
                class="pointer-events-none"
                :class="contentStyle ? 'absolute' : 'w-full h-full'"
                :style="[contentStyle, { opacity }]"
                @load="onImageLoad"
                @error="retryPreview"
            />
            <span v-if="failed" class="absolute inset-0 flex items-center justify-center text-xs">
                {{ t('graphicsCanvas.unavailable') }}
            </span>
        </div>
        <span class="absolute inset-0 border border-dashed border-base-content/30" />
        <span
            class="absolute bottom-full left-0 mb-0.5 px-1 text-[10px] leading-4 max-w-full truncate border border-base-content/30"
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

<style>
/* Unscoped on purpose: the animation name is referenced from an inline style,
   which scoped CSS does not rewrite. */
@keyframes graphic-marquee {
    from {
        transform: translateX(0);
    }

    to {
        transform: translateX(var(--marquee-shift));
    }
}

@keyframes graphic-marquee-v {
    from {
        transform: translateY(0);
    }

    to {
        transform: translateY(var(--marquee-shift));
    }
}
</style>
