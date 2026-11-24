<script setup lang="ts">
import { useI18n } from 'vue-i18n'
import type { ManualGraphicLayer } from '@/composables/manualGraphics'

defineProps<{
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
    edit: [layer: number]
    remove: [layer: number]
    clearAll: []
    command: [data: object]
}>()
const { t } = useI18n()
</script>

<template>
    <section class="min-w-0">
        <div class="flex items-center justify-between gap-2 mb-2">
            <h3 class="font-semibold">{{ t('graphicsPage.layers') }}</h3>
            <button type="button" class="btn btn-sm btn-primary" :disabled="busy || !canAdd" @click="emit('add')">
                <i class="bi-plus-lg" aria-hidden="true" />{{ t('graphicsPage.addLayer') }}
            </button>
        </div>
        <p v-if="!layers.length" class="text-sm text-base-content/70">{{ t('graphicsPage.noLayers') }}</p>
        <ul class="grid gap-2">
            <li
                v-for="layer in layers"
                :key="layer.layer"
                class="border rounded-sm"
                :class="selected === layer.layer ? 'border-info bg-base-200' : 'border-base-content/30'"
            >
                <button
                    type="button"
                    class="w-full text-start p-2 flex flex-wrap items-center gap-2"
                    :aria-pressed="selected === layer.layer"
                    @click="emit('select', layer.layer)"
                >
                    <span class="min-w-0 break-words font-medium">{{
                        layer.name || t('graphicsPage.unnamedLayer', { id: layer.layer })
                    }}</span>
                    <span class="badge badge-sm" :class="layer.active ? 'badge-success' : 'badge-ghost'">
                        {{
                            t(
                                layer.running
                                    ? layer.visible
                                        ? 'graphicsPage.started'
                                        : 'graphicsPage.hidden'
                                    : 'graphicsPage.layerStopped',
                            )
                        }}
                    </span>
                    <span v-if="dirty.includes(layer.layer)" class="text-xs text-warning">{{
                        t('graphicsPage.unsaved')
                    }}</span>
                </button>
                <div class="flex flex-wrap gap-1 px-2 pb-2">
                    <button
                        type="button"
                        class="btn btn-xs btn-square"
                        :disabled="busy || (!layer.running && !running)"
                        :title="t(layer.running ? 'graphicsPage.stop' : 'graphicsPage.start')"
                        :aria-label="t(layer.running ? 'graphicsPage.stop' : 'graphicsPage.start')"
                        @click="emit('command', { action: layer.running ? 'stop' : 'start', layer: layer.layer })"
                    >
                        <i :class="layer.running ? 'bi-stop-fill' : 'bi-play-fill'" aria-hidden="true" />
                    </button>
                    <button
                        type="button"
                        class="btn btn-xs btn-square"
                        :disabled="busy || !layer.running"
                        :title="t('graphicsPage.toggle')"
                        :aria-label="t('graphicsPage.toggle')"
                        @click="emit('command', { action: 'visibility', layer: layer.layer, visible: !layer.visible })"
                    >
                        <i :class="layer.visible ? 'bi-eye' : 'bi-eye-slash'" aria-hidden="true" />
                    </button>
                    <button
                        type="button"
                        class="btn btn-xs btn-square"
                        :disabled="busy"
                        :title="t('graphicsPage.edit')"
                        :aria-label="t('graphicsPage.edit')"
                        @click="emit('edit', layer.layer)"
                    >
                        <i class="bi-pencil" aria-hidden="true" />
                    </button>
                    <button
                        type="button"
                        class="btn btn-xs btn-square btn-error ml-auto"
                        :disabled="busy"
                        :title="t('graphicsPage.clear')"
                        :aria-label="t('graphicsPage.clear')"
                        @click="emit('remove', layer.layer)"
                    >
                        <i class="bi-trash" aria-hidden="true" />
                    </button>
                </div>
                <p v-if="layer.error" role="alert" class="text-error text-xs px-2 pb-2">{{ layer.error }}</p>
            </li>
        </ul>
        <button
            v-if="layers.length"
            type="button"
            class="btn btn-sm btn-outline btn-error mt-3"
            :disabled="busy"
            @click="emit('clearAll')"
        >
            {{ t('graphicsPage.clearAll') }}
        </button>
    </section>
</template>
