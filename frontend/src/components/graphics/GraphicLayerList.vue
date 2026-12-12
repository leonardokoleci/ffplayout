<script setup lang="ts">
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { ManualGraphicLayer } from '@/composables/manualGraphics'
import { graphicSourceIsHtml } from '@/composables/playlistGraphics'

const props = defineProps<{
    layers: ManualGraphicLayer[]
    selected?: number
    /** Layer numbers with unsaved layout changes made in the stage. */
    dirty: number[]
    busy: boolean
    running: boolean
    canAdd: boolean
}>()
const emit = defineEmits<{
    select: [layer: number]
    add: []
    addText: []
    templates: []
    edit: [layer: number]
    remove: [layer: number]
    clearAll: []
    command: [data: object]
    reorder: [from: number, to: number]
}>()
const { t } = useI18n()
const draggingLayer = ref<number>()
const dropTarget = ref<number>()

function dragStart(event: DragEvent, layer: number) {
    if (!event.dataTransfer) return
    draggingLayer.value = layer
    event.dataTransfer.effectAllowed = 'move'
    event.dataTransfer.setData('text/plain', String(layer))
}

function dragOver(event: DragEvent, layer: number) {
    if (draggingLayer.value === undefined || draggingLayer.value === layer) return
    event.preventDefault()
    if (event.dataTransfer) event.dataTransfer.dropEffect = 'move'
    dropTarget.value = layer
}

function dragLeave(layer: number) {
    if (dropTarget.value === layer) dropTarget.value = undefined
}

function drop(event: DragEvent, layer: number) {
    event.preventDefault()
    const from = draggingLayer.value ?? Number(event.dataTransfer?.getData('text/plain'))
    if (Number.isFinite(from) && from !== layer) emit('reorder', from, layer)
    dragEnd()
}

function dragEnd() {
    draggingLayer.value = undefined
    dropTarget.value = undefined
}

function move(index: number, offset: number) {
    const from = props.layers[index]
    const to = props.layers[index + offset]
    if (from && to) emit('reorder', from.layer, to.layer)
}

function closeMenu() {
    const el = document.activeElement
    if (el instanceof HTMLElement) el.blur()
}

function dotClass(layer: ManualGraphicLayer) {
    if (layer.error) return 'bg-error'
    if (layer.running && !layer.active) return 'bg-warning'
    if (layer.active) return 'bg-success'
    return 'bg-base-content/30'
}

function statusLabel(layer: ManualGraphicLayer) {
    if (layer.error) return t('graphicsPage.layerError')
    if (layer.running && !layer.active) return t('graphicsPage.startedNotRendering')

    return t(
        layer.running ? (layer.visible ? 'graphicsPage.started' : 'graphicsPage.hidden') : 'graphicsPage.layerStopped',
    )
}

function isHtmlLayer(layer: ManualGraphicLayer) {
    return graphicSourceIsHtml(layer.settings?.source)
}
</script>

<template>
    <section class="min-w-0">
        <!-- Toolbar -->
        <div class="flex items-center gap-2 mb-2">
            <h3 class="font-semibold mr-auto">
                {{ t('graphicsPage.layers') }}
                <span v-if="layers.length" class="text-base-content/60 font-normal">({{ layers.length }})</span>
            </h3>
            <button
                type="button"
                class="btn btn-sm btn-square btn-ghost"
                :title="t('graphicsTemplates.title')"
                :aria-label="t('graphicsTemplates.title')"
                @click="emit('templates')"
            >
                <i class="bi-collection" aria-hidden="true" />
            </button>
            <button
                type="button"
                class="btn btn-sm btn-ghost"
                :disabled="busy || !canAdd"
                :title="t('graphicsText.addText')"
                :aria-label="t('graphicsText.addText')"
                @click="emit('addText')"
            >
                <i class="bi-fonts" aria-hidden="true" />
                <span class="hidden sm:inline">{{ t('graphicsText.addText') }}</span>
            </button>
            <button type="button" class="btn btn-sm btn-primary" :disabled="busy || !canAdd" @click="emit('add')">
                <i class="bi-plus-lg" aria-hidden="true" />{{ t('graphicsPage.addLayer') }}
            </button>
        </div>

        <p v-if="!layers.length" class="text-sm text-base-content/70 py-6 text-center">
            {{ t('graphicsPage.noLayers') }}
        </p>

        <!-- Layers: capped height with its own scrollbar so large layer sets
             keep the page layout stable -->
        <ul
            v-else
            class="border border-base-content/20 rounded-sm divide-y divide-base-content/10 max-h-[26rem] overflow-y-auto overscroll-contain"
        >
            <li
                v-for="(layer, index) in layers"
                :key="layer.layer"
                class="relative flex flex-wrap items-center gap-1 pl-1 pr-1 py-1 border-s-4 transition-colors"
                :class="[
                    selected === layer.layer ? 'border-s-info bg-base-200' : 'border-s-transparent hover:bg-base-200/50',
                    dropTarget === layer.layer ? 'outline outline-2 -outline-offset-2 outline-primary' : '',
                    draggingLayer === layer.layer ? 'opacity-50' : '',
                ]"
                :draggable="!busy"
                @dragstart="dragStart($event, layer.layer)"
                @dragover="dragOver($event, layer.layer)"
                @dragleave="dragLeave(layer.layer)"
                @drop="drop($event, layer.layer)"
                @dragend="dragEnd"
            >
                <i
                    class="bi-grip-vertical text-base-content/40 cursor-grab shrink-0"
                    :title="t('graphicsPage.dragToReorder')"
                    aria-hidden="true"
                />

                <!-- Name + status -->
                <button
                    type="button"
                    class="flex-1 min-w-0 text-start py-1 flex items-center gap-2"
                    :aria-pressed="selected === layer.layer"
                    :title="layer.error || statusLabel(layer)"
                    @click="emit('select', layer.layer)"
                >
                    <span
                        class="size-2.5 rounded-full shrink-0"
                        :class="dotClass(layer)"
                        role="img"
                        :aria-label="statusLabel(layer)"
                    />
                    <span class="min-w-0 flex-1">
                        <span class="block truncate font-medium">{{
                            layer.name || t('graphicsPage.unnamedLayer', { id: layer.layer })
                        }}</span>
                        <span class="block truncate text-xs text-base-content/60">
                            {{ statusLabel(layer) }}
                            <template v-if="dirty.includes(layer.layer)">
                                ·
                                <span class="text-warning">{{ t('graphicsPage.unsaved') }}</span>
                            </template>
                        </span>
                    </span>
                </button>

                <!-- Primary actions -->
                <button
                    type="button"
                    class="btn btn-xs btn-square"
                    :class="layer.running ? 'btn-outline' : 'btn-success'"
                    :disabled="busy || (!layer.running && !running)"
                    :title="t(layer.running ? 'graphicsPage.stop' : 'graphicsPage.start')"
                    :aria-label="t(layer.running ? 'graphicsPage.stop' : 'graphicsPage.start')"
                    @click="emit('command', { action: layer.running ? 'stop' : 'start', layer: layer.layer })"
                >
                    <i :class="layer.running ? 'bi-stop-fill' : 'bi-play-fill'" aria-hidden="true" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square btn-ghost"
                    :disabled="busy || !layer.running"
                    :title="t('graphicsPage.toggle')"
                    :aria-label="t('graphicsPage.toggle')"
                    @click="emit('command', { action: 'visibility', layer: layer.layer, visible: !layer.visible })"
                >
                    <i :class="layer.visible ? 'bi-eye' : 'bi-eye-slash'" aria-hidden="true" />
                </button>
                <button
                    v-if="isHtmlLayer(layer)"
                    type="button"
                    class="btn btn-xs btn-square btn-ghost"
                    :disabled="busy || !layer.running"
                    :title="t('graphicsPage.reload')"
                    :aria-label="t('graphicsPage.reload')"
                    @click="emit('command', { action: 'reload', layer: layer.layer })"
                >
                    <i class="bi-arrow-clockwise" aria-hidden="true" />
                </button>
                <button
                    type="button"
                    class="btn btn-xs btn-square btn-ghost"
                    :disabled="busy"
                    :title="t('graphicsPage.edit')"
                    :aria-label="t('graphicsPage.edit')"
                    @click="emit('edit', layer.layer)"
                >
                    <i class="bi-pencil" aria-hidden="true" />
                </button>

                <!-- Secondary actions -->
                <div class="dropdown dropdown-end">
                    <button
                        type="button"
                        tabindex="0"
                        class="btn btn-xs btn-square btn-ghost"
                        :disabled="busy"
                        aria-haspopup="menu"
                        :aria-label="t('graphicsPage.layers')"
                    >
                        <i class="bi-three-dots-vertical" aria-hidden="true" />
                    </button>
                    <ul tabindex="0" class="dropdown-content menu menu-sm bg-base-100 rounded-sm shadow z-10 w-44 p-1">
                        <li :class="{ 'menu-disabled': index === 0 }">
                            <button type="button" :disabled="index === 0" @click="move(index, -1), closeMenu()">
                                <i class="bi-arrow-up" aria-hidden="true" />{{ t('graphicsPage.moveUp') }}
                            </button>
                        </li>
                        <li :class="{ 'menu-disabled': index === layers.length - 1 }">
                            <button
                                type="button"
                                :disabled="index === layers.length - 1"
                                @click="move(index, 1), closeMenu()"
                            >
                                <i class="bi-arrow-down" aria-hidden="true" />{{ t('graphicsPage.moveDown') }}
                            </button>
                        </li>
                        <li>
                            <button
                                type="button"
                                class="text-error"
                                @click="emit('remove', layer.layer), closeMenu()"
                            >
                                <i class="bi-trash" aria-hidden="true" />{{ t('graphicsPage.clear') }}
                            </button>
                        </li>
                    </ul>
                </div>

                <p
                    v-if="layer.error"
                    role="alert"
                    class="basis-full text-error text-xs ps-6 pb-1 break-words"
                >
                    {{ layer.error }}
                </p>
            </li>
        </ul>

        <div v-if="layers.length" class="flex justify-end mt-2">
            <button type="button" class="btn btn-xs btn-ghost text-error" :disabled="busy" @click="emit('clearAll')">
                <i class="bi-trash" aria-hidden="true" />{{ t('graphicsPage.clearAll') }}
            </button>
        </div>
    </section>
</template>