<script setup lang="ts">
import { computed, ref, unref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useGraphicMetadata } from '@/composables/graphicMetadata'
import { graphicFitSize } from '@/composables/graphicsLayout'
import {
    clampGraphicCrop,
    cropForAspect,
    fullGraphicCrop,
    graphicCropFromHandle,
    graphicSourceIsHtml,
    htmlLayoutFromSize,
    type GraphicEvent,
} from '@/composables/playlistGraphics'
import GraphicCropEditor from './GraphicCropEditor.vue'

type Pair = [number, number]
type Crop = [number, number, number, number]

const props = defineProps<{
    settings: GraphicEvent
    channel: number
    canvas: Pair
    disabled?: boolean
}>()
const emit = defineEmits<{ patch: [Partial<GraphicEvent>] }>()
const { t } = useI18n()

const meta = useGraphicMetadata(
    () => props.channel,
    () => props.settings.source?.trim(),
)
const isHtml = computed(() => graphicSourceIsHtml(props.settings.source))
const sourceSize = computed<Pair | undefined>(() => {
    const value = unref(meta) as { width?: number | null; height?: number | null } | undefined
    return value?.width && value?.height ? [value.width, value.height] : undefined
})
const viewport = computed<Pair>(() => props.settings.size ?? sourceSize.value ?? [1280, 720])
const crop = computed<Crop | null>(() => props.settings.crop ?? null)
const cropSource = computed<Pair>(() => {
    if (isHtml.value) return viewport.value
    if (sourceSize.value) return sourceSize.value
    if (crop.value) return [crop.value[0] + crop.value[2], crop.value[1] + crop.value[3]]
    return viewport.value
})
const lastCrop = ref<Crop | null>(props.settings.crop ? ([...props.settings.crop] as Crop) : null)
watch(
    () => props.settings.crop,
    (value) => {
        if (value) lastCrop.value = [...value] as Crop
    },
)
const placed = computed<Pair>(() => {
    if (isHtml.value && crop.value) return [crop.value[2], crop.value[3]]
    if (isHtml.value) return viewport.value
    return props.settings.size ?? (crop.value ? [crop.value[2], crop.value[3]] : viewport.value)
})
const plainAspect = computed<Pair | undefined>(() =>
    !isHtml.value && props.settings.size ? props.settings.size : undefined,
)
const position = computed<Pair>(() => props.settings.position ?? [0, 0])
const viewportPresets: Pair[] = [
    [1280, 720],
    [1920, 1080],
    [960, 540],
    [640, 360],
]

function patch(value: Partial<GraphicEvent>) {
    emit('patch', value)
}

function number(event: Event): number {
    return (event.target as HTMLInputElement).valueAsNumber
}

function even(value: number, fallback: number, maximum = 8192): number {
    if (!Number.isFinite(value)) return fallback
    return Math.max(2, Math.min(maximum, Math.round(value / 2) * 2))
}

function integer(value: number, fallback: number): number {
    return Number.isFinite(value) ? Math.round(value) : fallback
}

function applyViewport(value: Pair) {
    if (!crop.value) {
        patch({ size: value })
        return
    }
    if (!isHtml.value) {
        patch({ size: value, crop: cropForAspect(crop.value, value, cropSource.value) })
        return
    }
    const scale: Pair = [value[0] / viewport.value[0], value[1] / viewport.value[1]]
    const next: Crop = [
        Math.round(crop.value[0] * scale[0]),
        Math.round(crop.value[1] * scale[1]),
        Math.round(crop.value[2] * scale[0]),
        Math.round(crop.value[3] * scale[1]),
    ]
    patch({ size: value, crop: clampGraphicCrop(next, value) })
}

function setViewport(axis: number, value: number) {
    const next: Pair = [...viewport.value]
    next[axis] = even(value, next[axis])
    applyViewport(next)
}

function setPlainSize(axis: number, value: number) {
    const next: Pair = [...viewport.value]
    next[axis] = even(value, next[axis])
    if (!crop.value || !props.settings.size) {
        patch({ size: next })
        return
    }
    patch({ size: next, crop: cropForAspect(crop.value, next, cropSource.value) })
}

function setCrop(axis: number, value: number) {
    if (!crop.value) return
    const next: Crop = [...crop.value]
    if (axis < 2) {
        next[axis] = integer(value, next[axis])
        patch({ crop: clampGraphicCrop(next, cropSource.value) })
        return
    }
    if (plainAspect.value && axis === 2) {
        patch({
            crop: graphicCropFromHandle(
                crop.value,
                [value - crop.value[2], 0],
                [1, 1],
                cropSource.value,
                'resize-r',
                plainAspect.value,
            ),
        })
        return
    }
    if (plainAspect.value && axis === 3) {
        patch({
            crop: graphicCropFromHandle(
                crop.value,
                [0, value - crop.value[3]],
                [1, 1],
                cropSource.value,
                'resize-b',
                plainAspect.value,
            ),
        })
        return
    }
    next[axis] = even(value, next[axis], cropSource.value[axis - 2])
    patch({ crop: clampGraphicCrop(next, cropSource.value) })
}

function setPosition(axis: number, value: number) {
    const next: Pair = [...position.value]
    next[axis] = integer(value, next[axis])
    patch({ position: next })
}

function fullFrameCrop() {
    const full = fullGraphicCrop(cropSource.value)
    return plainAspect.value ? cropForAspect(full, plainAspect.value, cropSource.value) : full
}

function toggleCrop(enabled: boolean) {
    if (!enabled) {
        patch({ crop: null })
        return
    }
    const remembered = lastCrop.value
        ? plainAspect.value
            ? cropForAspect(lastCrop.value, plainAspect.value, cropSource.value)
            : clampGraphicCrop(lastCrop.value, cropSource.value)
        : fullFrameCrop()
    patch({ crop: remembered })
}

function fillCrop() {
    patch({ crop: fullFrameCrop() })
}

function fit() {
    const fitted = graphicFitSize(placed.value, props.canvas)
    if (!crop.value) {
        patch({ size: fitted })
        return
    }
    if (isHtml.value) {
        patch(htmlLayoutFromSize(crop.value, viewport.value, fitted))
        return
    }
    patch({ size: fitted, crop: cropForAspect(crop.value, fitted, cropSource.value) })
}

function center() {
    const next: Pair = [0, 1].map((axis) =>
        integer((props.canvas[axis] - placed.value[axis]) / 2, position.value[axis]),
    ) as Pair
    patch({ position: next })
}
</script>

<template>
    <div class="grid gap-3">
        <section class="rounded-box border border-base-300 p-3">
            <div class="flex flex-wrap items-center gap-2">
                <h3 class="font-semibold mr-auto">{{ t('graphicsEditor.layout') }}</h3>
                <button type="button" class="btn btn-xs" :disabled="disabled" @click="fit">
                    {{ t('graphicsEditor.fit') }}
                </button>
                <button type="button" class="btn btn-xs" :disabled="disabled" @click="center">
                    {{ t('graphicsEditor.center') }}
                </button>
            </div>
            <div class="grid grid-cols-2 gap-2 mt-3">
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.x') }}</span>
                    <input
                        type="number"
                        step="1"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="position[0]"
                        @input="setPosition(0, number($event))"
                    />
                </label>
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.y') }}</span>
                    <input
                        type="number"
                        step="1"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="position[1]"
                        @input="setPosition(1, number($event))"
                    />
                </label>
            </div>
        </section>

        <section v-if="isHtml" class="rounded-box border border-base-300 p-3">
            <h3 class="font-semibold">{{ t('graphicsEditor.browserViewport') }}</h3>
            <p class="text-xs text-base-content/70 mt-1">{{ t('graphicsEditor.viewportHelp') }}</p>
            <div class="flex flex-wrap gap-1 mt-2">
                <button
                    v-for="preset in viewportPresets"
                    :key="preset.join('x')"
                    type="button"
                    class="btn btn-xs"
                    :class="preset[0] === viewport[0] && preset[1] === viewport[1] ? 'btn-primary' : ''"
                    :disabled="disabled"
                    @click="applyViewport(preset)"
                >
                    {{ preset[0] }} × {{ preset[1] }}
                </button>
            </div>
            <div class="grid grid-cols-2 gap-2 mt-3">
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.width') }}</span>
                    <input
                        type="number"
                        min="2"
                        max="8192"
                        step="2"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="viewport[0]"
                        @input="setViewport(0, number($event))"
                    />
                </label>
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.height') }}</span>
                    <input
                        type="number"
                        min="2"
                        max="8192"
                        step="2"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="viewport[1]"
                        @input="setViewport(1, number($event))"
                    />
                </label>
            </div>
        </section>

        <section v-else class="rounded-box border border-base-300 p-3">
            <h3 class="font-semibold">{{ t('graphicsEditor.sizeOnCanvas') }}</h3>
            <div class="grid grid-cols-2 gap-2 mt-3">
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.width') }}</span>
                    <input
                        type="number"
                        min="2"
                        max="8192"
                        step="2"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="viewport[0]"
                        @input="setPlainSize(0, number($event))"
                    />
                </label>
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.height') }}</span>
                    <input
                        type="number"
                        min="2"
                        max="8192"
                        step="2"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="viewport[1]"
                        @input="setPlainSize(1, number($event))"
                    />
                </label>
            </div>
        </section>

        <section class="rounded-box border border-base-300 p-3">
            <div class="flex flex-wrap items-center gap-2">
                <h3 class="font-semibold mr-auto">
                    {{ isHtml ? t('graphicsEditor.visibleRegion') : t('graphicsEditor.sourceCrop') }}
                </h3>
                <button
                    type="button"
                    class="btn btn-xs"
                    :disabled="disabled"
                    @click="toggleCrop(!crop)"
                >
                    {{ crop ? t('graphicsEditor.cropOff') : t('graphicsEditor.cropOn') }}
                </button>
                <button v-if="crop" type="button" class="btn btn-xs" :disabled="disabled" @click="fillCrop">
                    {{ t('graphicsEditor.fullFrame') }}
                </button>
            </div>
            <p class="text-xs text-base-content/70 mt-1">
                {{ isHtml ? t('graphicsEditor.visibleRegionHelp') : t('graphicsEditor.cropHelp') }}
            </p>
            <div v-if="crop" class="grid grid-cols-2 gap-2 mt-3">
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.x') }}</span>
                    <input
                        type="number"
                        min="0"
                        step="1"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="crop[0]"
                        @input="setCrop(0, number($event))"
                    />
                </label>
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.y') }}</span>
                    <input
                        type="number"
                        min="0"
                        step="1"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="crop[1]"
                        @input="setCrop(1, number($event))"
                    />
                </label>
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.width') }}</span>
                    <input
                        type="number"
                        min="2"
                        max="8192"
                        step="2"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="crop[2]"
                        @input="setCrop(2, number($event))"
                    />
                </label>
                <label class="fieldset">
                    <span>{{ t('graphicsEditor.height') }}</span>
                    <input
                        type="number"
                        min="2"
                        max="8192"
                        step="2"
                        class="input input-sm w-full"
                        :disabled="disabled"
                        :value="crop[3]"
                        @input="setCrop(3, number($event))"
                    />
                </label>
            </div>
            <GraphicCropEditor
                v-if="crop && settings.source"
                class="mt-3"
                :channel="channel"
                :source="settings.source"
                :source-size="cropSource"
                :is-html="isHtml"
                :aspect="plainAspect"
                :model-value="crop"
                :disabled="disabled"
                @update:model-value="patch({ crop: $event })"
                @grow-viewport="patch({ size: $event })"
            />
        </section>
    </div>
</template>
