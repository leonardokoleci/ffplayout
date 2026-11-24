<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { cloneDeep } from 'es-toolkit/object'
import { useI18n } from 'vue-i18n'
import { authFetch } from '@/composables/authFetch'
import { browseChannelPaths } from '@/composables/fileBrowser'
import { newGraphicEvent, clampHtmlCrop, type GraphicEvent } from '@/composables/playlistGraphics'
import { useManualGraphicsControl, type ManualGraphicLayer } from '@/composables/manualGraphics'
import { useConfig } from '@/stores/config'
import GraphicLayerList from './GraphicLayerList.vue'
import GraphicLayerDialog from './GraphicLayerDialog.vue'
import GraphicsStage from './GraphicsStage.vue'

type Pair = [number, number]
type Layout = { position?: Pair; size?: Pair; crop?: [number, number, number, number] }

const { t } = useI18n()
const config = useConfig()
const channel = computed(() => config.channels[config.i]?.id)
const { status, busy, error, refresh, command, reset } = useManualGraphicsControl(() => channel.value, authFetch)

const selected = ref<number>()
/** Position / size changes made in the stage that are not saved yet, per layer. */
const pending = ref<Record<number, Layout>>({})
const dialog = ref<{ mode: 'add' | 'edit'; layer: number; name: string; settings: GraphicEvent }>()

const layers = computed(() => status.value?.layers ?? [])
const listed = computed(() => [...layers.value].sort((a, b) => b.layer - a.layer))
const stageLayers = computed<ManualGraphicLayer[]>(() =>
    layers.value.map((layer) =>
        pending.value[layer.layer]
            ? { ...layer, settings: { ...layer.settings, ...pending.value[layer.layer] } }
            : layer,
    ),
)
const current = computed(() => stageLayers.value.find((layer) => layer.layer === selected.value))
const dirty = computed(() => Object.keys(pending.value).map(Number))
const isDirty = computed(() => selected.value !== undefined && dirty.value.includes(selected.value))
let generation = 0

function isHtml(source?: string) {
    return !!source && (/^https?:\/\//i.test(source.trim()) || /\.html?$/i.test(source.trim()))
}

function layout(layer: number, value: Layout) {
    const target = layers.value.find((item) => item.layer === layer)
    // For HTML `size` is the page viewport; stage resizing adjusts the crop region.
    if (target && isHtml(target.settings?.source) && target.settings?.crop != null && value.size) {
        const crop = target.settings.crop
        const viewport = target.settings.size ?? ([1280, 720] as [number, number])
        const next: Layout = { crop: clampHtmlCrop([crop[0], crop[1], value.size[0], value.size[1]], viewport) }
        if (value.position) next.position = value.position
        value = next
    }
    pending.value = { ...pending.value, [layer]: { ...pending.value[layer], ...value } }
}

function discard() {
    if (selected.value === undefined) return
    const { [selected.value]: _, ...rest } = pending.value
    pending.value = rest
}

/** Wait for the server's copy before dropping the local layout, so the layer does not jump back for a moment. */
async function settle(layer: number) {
    await refresh()
    const { [layer]: _, ...rest } = pending.value
    pending.value = rest
}

async function applyLayout(action: 'save' | 'take' | 'live') {
    const layer = current.value
    if (!layer) return
    const settings = layer.settings
    if (action === 'live') {
        const ok = await command({
            action: 'update',
            layer: layer.layer,
            position: settings.position,
            opacity: settings.opacity,
            z_index: settings.z_index,
            fade_in: settings.fade_in ?? 0,
            fade_out: settings.fade_out ?? 0,
        })
        if (ok && pending.value[layer.layer]) {
            // The live update carries the position only; a pending size still needs Save.
            const { position: _, ...rest } = pending.value[layer.layer]
            pending.value = { ...pending.value, [layer.layer]: rest }
        }
        return
    }
    if (await command({ action, layer: layer.layer, name: layer.name, settings })) await settle(layer.layer)
}

function add() {
    const next = Math.max(0, ...layers.value.map((layer) => layer.layer)) + 1
    dialog.value = { mode: 'add', layer: next, name: '', settings: newGraphicEvent('take', 0, next) }
}

function edit(id: number) {
    const layer = stageLayers.value.find((item) => item.layer === id)
    if (layer) dialog.value = { mode: 'edit', layer: id, name: layer.name, settings: cloneDeep(layer.settings) }
}

async function saveDialog(value: { action: 'save' | 'take'; name: string; settings: GraphicEvent }) {
    const target = dialog.value
    if (!target) return
    const ok = await command({
        action: value.action,
        layer: value.settings.layer,
        name: value.name,
        settings: value.settings,
    })
    if (!ok || dialog.value !== target) return
    dialog.value = undefined
    selected.value = value.settings.layer
    await settle(target.layer)
}

async function remove(id: number) {
    const layer = layers.value.find((item) => item.layer === id)
    const label = layer?.name || t('graphicsPage.unnamedLayer', { id })
    if (!window.confirm(t('graphicsPage.confirmDelete', { name: label }))) return
    if (!(await command({ action: 'clear', layer: id }))) return
    if (selected.value === id) selected.value = undefined
    const { [id]: _, ...rest } = pending.value
    pending.value = rest
}

async function clearAll() {
    if (!window.confirm(t('graphicsPage.confirmClearAll'))) return
    if (await command({ action: 'clear_all' })) {
        selected.value = undefined
        pending.value = {}
    }
}

function load(path: string, initial: boolean, signal: AbortSignal) {
    return browseChannelPaths(channel.value!, path, initial, signal)
}

watch(
    channel,
    () => {
        generation++
        reset()
        selected.value = undefined
        pending.value = {}
        dialog.value = undefined
        void refresh()
    },
    { immediate: true },
)
// A layer deleted elsewhere must not stay selected or keep a stale layout.
watch(layers, (list) => {
    if (selected.value !== undefined && !list.some((layer) => layer.layer === selected.value))
        selected.value = undefined
    const alive = new Set(list.map((layer) => layer.layer))
    const stale = dirty.value.filter((id) => !alive.has(id))
    if (stale.length)
        pending.value = Object.fromEntries(Object.entries(pending.value).filter(([id]) => alive.has(Number(id))))
})
const timer = setInterval(refresh, 1000)
onBeforeUnmount(() => {
    generation++
    clearInterval(timer)
    reset()
})
</script>

<template>
    <div class="w-full max-w-7xl mx-auto">
        <p class="mb-4">{{ t('graphicsPage.manualHelp') }}</p>
        <p v-if="error" role="alert" class="text-error my-2">{{ error }}</p>
        <p v-if="status && !status.running" class="text-warning mb-3">{{ t('graphicsPage.stopped') }}</p>
        <div v-if="status && channel" class="grid gap-4 lg:grid-cols-[20rem_minmax(0,1fr)] items-start">
            <GraphicLayerList
                :layers="listed"
                :selected="selected"
                :dirty="dirty"
                :busy="busy"
                :running="status.running"
                :can-add="layers.length < 8"
                @select="selected = $event"
                @add="add"
                @edit="edit"
                @remove="remove"
                @clear-all="clearAll"
                @command="command"
            />
            <div class="min-w-0 lg:sticky lg:top-2">
                <GraphicsStage
                    :channel="channel"
                    :canvas="status.canvas"
                    :layers="stageLayers"
                    :selected="selected"
                    @select="selected = $event"
                    @layout="layout"
                />
                <div v-if="current" class="flex flex-wrap items-center gap-2 mt-3">
                    <span class="text-sm font-medium min-w-0 break-words">{{
                        current.name || t('graphicsPage.unnamedLayer', { id: current.layer })
                    }}</span>
                    <span v-if="isDirty" class="text-xs text-warning">{{ t('graphicsPage.unsaved') }}</span>
                    <span class="flex flex-wrap gap-2 ml-auto">
                        <button
                            class="btn btn-sm btn-primary"
                            :disabled="busy || !isDirty"
                            @click="applyLayout('save')"
                        >
                            {{ t('graphicsPage.saveLayer') }}
                        </button>
                        <button
                            class="btn btn-sm btn-success"
                            :disabled="busy || !status.running"
                            @click="applyLayout('take')"
                        >
                            {{ t('graphicsPage.take') }}
                        </button>
                        <button
                            class="btn btn-sm"
                            :disabled="busy || !isDirty || !current.running"
                            @click="applyLayout('live')"
                        >
                            {{ t('graphicsPage.update') }}
                        </button>
                        <button class="btn btn-sm btn-ghost" :disabled="!isDirty" @click="discard">
                            {{ t('graphicsPage.resetEdits') }}
                        </button>
                    </span>
                </div>
            </div>
        </div>
        <GraphicLayerDialog
            v-if="channel && status"
            :show="!!dialog"
            :title="dialog?.mode === 'add' ? t('graphicsPage.newLayer') : t('graphicsPage.edit')"
            :channel="channel"
            :canvas="status.canvas"
            :load="load"
            :initial-name="dialog?.name ?? ''"
            :initial-settings="dialog?.settings ?? newGraphicEvent('take', 0, 1)"
            :fixed-layer="dialog?.mode === 'edit'"
            :busy="busy"
            :running="status.running"
            @close="dialog = undefined"
            @save="saveDialog"
        />
    </div>
</template>
