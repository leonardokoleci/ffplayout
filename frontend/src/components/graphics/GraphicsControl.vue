<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue'
import { cloneDeep } from 'es-toolkit/object'
import { useI18n } from 'vue-i18n'
import { authFetch } from '@/composables/authFetch'
import { confirmDialog } from '@/composables/confirm'
import { browseChannelPaths } from '@/composables/fileBrowser'
import type { GraphicResizeHandle } from '@/composables/graphicsLayout'
import {
    cropForAspect,
    graphicSourceIsHtml,
    newGraphicEvent,
    newTextGraphicEvent,
    htmlLayoutFromSize,
    type GraphicEvent,
} from '@/composables/playlistGraphics'
import {
    graphicLayerOrder,
    reorderGraphicZ,
    useManualGraphicsControl,
    type ManualGraphicLayer,
} from '@/composables/manualGraphics'
import {
    deleteGraphicsTemplate,
    downloadGraphicsTemplate,
    listGraphicsTemplates,
    saveGraphicsTemplate,
    type GraphicsTemplateDetail,
    type GraphicsTemplateLayer,
} from '@/composables/graphicsTemplates'
import GenericModal from '@/components/utils/GenericModal.vue'
import { useConfig } from '@/stores/config'
import GraphicLayerList from './GraphicLayerList.vue'
import GraphicLayerDialog from './GraphicLayerDialog.vue'
import GraphicsStage from './GraphicsStage.vue'

type Pair = [number, number]
type Layout = {
    position?: Pair
    size?: Pair
    crop?: [number, number, number, number] | null
    handle?: GraphicResizeHandle
}

// Sanity cap mirroring ff_engine::MAX_MANUAL_LAYERS; far beyond operator use.
const MAX_LAYERS = 1024

const { t, te } = useI18n()

// English fallbacks so the page reads well before translations are added
const fallbacks: Record<string, string> = {
    loading: 'Loading graphics…',
    onAir: 'On air',
    offAir: 'Off air',
    noLayers: 'No graphics layers yet. Add a graphic or a text layer to get started.',
    selectHint: 'Select a layer in the list or on the stage to move and resize it.',
    layerLimit: 'Layer limit reached ({max}).',
    saveTip: 'Keep this position and size for the layer. Does not change what is on air.',
    updateTip: 'Move the layer that is on air to this position now. A changed size still needs Save.',
    takeTip: 'Put the layer on air with the current layout.',
    discardTip: 'Throw away the unsaved layout changes for this layer.',
    whyUpdateOff: 'Update is available when the layer is on air and has unsaved changes.',
    whyTakeOff: 'Take is not available while the playout is stopped.',
    unsavedOthers: '{count} other layer(s) have unsaved layout changes.',
    templateSaveTitle: 'Save layers as template',
    templateNoLayer: 'Add at least one layer before saving a template.',
    templateSaved: 'Saved templates',
    templateImport: 'Import from file',
    templateImportTip: 'Replace all current layers with a template file and save it to the list',
    templateApplyTip: 'Replace all current layers with this template',
}

function L(key: string, params: Record<string, unknown> = {}): string {
    const full = `graphicsPage.ui.${key}`
    if (te(full)) return t(full, params)
    return (fallbacks[key] ?? key).replace(/\{(\w+)\}/g, (_, k) => String(params[k] ?? ''))
}

const config = useConfig()
const channel = computed(() => config.channels[config.i]?.id)
const { status, busy, error, refresh, command, reset } = useManualGraphicsControl(() => channel.value, authFetch)

const selected = ref<number>()
/** Position / size changes made in the stage that are not saved yet, per layer. */
const pending = ref<Record<number, Layout>>({})
const dialog = ref<{ mode: 'add' | 'edit'; layer: number; name: string; settings: GraphicEvent }>()

const layers = computed(() => status.value?.layers ?? [])
const listed = computed(() => graphicLayerOrder(layers.value))
const stageLayers = computed<ManualGraphicLayer[]>(() =>
    layers.value.map((layer) =>
        pending.value[layer.layer]
            ? { ...layer, settings: { ...layer.settings, ...pending.value[layer.layer] } }
            : layer,
    ),
)
const current = computed(() => stageLayers.value.find((layer) => layer.layer === selected.value))
const currentLabel = computed(() =>
    current.value ? current.value.name || t('graphicsPage.unnamedLayer', { id: current.value.layer }) : '',
)
const dirty = computed(() => Object.keys(pending.value).map(Number))
const isDirty = computed(() => selected.value !== undefined && dirty.value.includes(selected.value))
const otherDirty = computed(() => dirty.value.filter((id) => id !== selected.value).length)
const canAddLayer = computed(() => layers.value.length < MAX_LAYERS)

/** One line that explains why a button is greyed out, shown instead of leaving the user guessing. */
const barHint = computed(() => {
    if (!current.value || !status.value) return ''
    if (!status.value.running) return L('whyTakeOff')
    if (isDirty.value && !current.value.running) return L('whyUpdateOff')
    return ''
})

function nextLayerNumber() {
    return Math.max(0, ...layers.value.map((layer) => layer.layer)) + 1
}

function setPending(layer: number, patch: Layout) {
    const next = { ...pending.value }
    if (Object.keys(patch).length) next[layer] = patch
    else delete next[layer]
    pending.value = next
}

function layout(layer: number, value: Layout) {
    const target = stageLayers.value.find((item) => item.layer === layer)
    if (value.crop !== undefined) {
        const patch = { ...value }
        delete patch.handle
        pending.value = { ...pending.value, [layer]: { ...pending.value[layer], ...patch } }
        return
    }
    if (target && graphicSourceIsHtml(target.settings?.source) && target.settings?.crop != null && value.size) {
        const crop = target.settings.crop
        const viewport = target.settings.size ?? ([1280, 720] as [number, number])
        const resized = htmlLayoutFromSize(crop, viewport, value.size)
        const next: Layout = { size: resized.size, crop: resized.crop }
        if (value.position) next.position = value.position
        value = next
    } else if (target && !graphicSourceIsHtml(target.settings?.source) && target.settings?.crop != null && value.size) {
        const crop = target.settings.crop
        const source: Pair = [crop[0] + crop[2], crop[1] + crop[3]]
        value = { ...value, crop: cropForAspect(crop, value.size, source) }
    }
    const patch = { ...value }
    delete patch.handle
    pending.value = { ...pending.value, [layer]: { ...pending.value[layer], ...patch } }
}

function discard() {
    if (selected.value === undefined) return
    const rest = { ...pending.value }
    delete rest[selected.value]
    pending.value = rest
}

/** Wait for the server's copy before dropping the local layout, so the layer does not jump back for a moment. */
async function settle(layer: number) {
    await refresh()
    const rest = { ...pending.value }
    delete rest[layer]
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
        })
        if (ok && pending.value[layer.layer]) {
            // The live update carries the position only; a pending size still needs Save.
            const rest = { ...pending.value[layer.layer] }
            delete rest.position
            // An empty entry would keep the layer marked as unsaved forever.
            setPending(layer.layer, rest)
        }
        return
    }
    if (await command({ action, layer: layer.layer, name: layer.name, settings })) await settle(layer.layer)
}

async function reorder(from: number, to: number) {
    for (const change of reorderGraphicZ(layers.value, from, to)) {
        const layer = layers.value.find((item) => item.layer === change.layer)
        if (!layer) return
        const ok = await command({
            action: 'update',
            layer: layer.layer,
            position: layer.settings.position,
            opacity: layer.settings.opacity,
            z_index: change.z_index,
        })
        if (!ok) return
    }
}

function add() {
    if (!canAddLayer.value) return
    const next = nextLayerNumber()
    dialog.value = { mode: 'add', layer: next, name: '', settings: newGraphicEvent('take', 0, next) }
}

function addText() {
    if (!canAddLayer.value) return
    const next = nextLayerNumber()
    dialog.value = { mode: 'add', layer: next, name: '', settings: newTextGraphicEvent(0, next) }
}

/* ---------- templates ---------- */
const templatesOpen = ref(false)
const templates = ref<GraphicsTemplateDetail[]>([])
const templatesBusy = ref(false)
const templateName = ref('')
const templateError = ref('')
const templateSelection = ref<number[]>([])
const uploadInput = ref<HTMLInputElement>()

const pickedTemplateLayers = computed(() => listed.value.filter((layer) => templateSelection.value.includes(layer.layer)))

function formatCreated(value: unknown): string {
    const date = new Date(String(value))
    return Number.isNaN(date.getTime()) ? String(value ?? '') : date.toLocaleString()
}

function selectEveryTemplateLayer() {
    templateSelection.value = listed.value.map((layer) => layer.layer)
}

function toggleTemplateLayer(id: number, checked: boolean) {
    const selection = new Set(templateSelection.value)
    if (checked) selection.add(id)
    else selection.delete(id)
    templateSelection.value = [...selection]
}

async function loadTemplates() {
    templatesBusy.value = true
    templateError.value = ''
    try {
        templates.value = await listGraphicsTemplates()
    } catch (loadError) {
        templateError.value = String(loadError)
    } finally {
        templatesBusy.value = false
    }
}

async function openTemplates() {
    templatesOpen.value = true
    selectEveryTemplateLayer()
    await loadTemplates()
}

function closeTemplates() {
    templatesOpen.value = false
    templateName.value = ''
    templateError.value = ''
}

async function saveLayersAsTemplate() {
    const layers = pickedTemplateLayers.value
    if (!layers.length) {
        templateError.value = t('graphicsTemplates.selectLayers')
        return
    }
    const name = templateName.value.trim()
    if (!name) {
        templateError.value = t('graphicsTemplates.nameRequired')
        return
    }
    templatesBusy.value = true
    templateError.value = ''
    try {
        const picked: GraphicsTemplateLayer[] = layers.map((layer) => ({
            name: layer.name,
            settings: cloneDeep(layer.settings),
            running: layer.running,
            visible: layer.visible,
        }))
        await saveGraphicsTemplate(name, picked)
        templateName.value = ''
        await loadTemplates()
    } catch (saveError) {
        templateError.value = String(saveError)
    } finally {
        templatesBusy.value = false
    }
}

async function applyTemplate(template: GraphicsTemplateDetail) {
    if (!template.layers.length) {
        templateError.value = t('graphicsTemplates.invalidFile')
        return
    }
    const confirmed =
        !layers.value.length ||
        (await confirmDialog({ message: t('graphicsTemplates.applyConfirm', { name: template.name }) }))

    if (!confirmed) return
    templatesBusy.value = true
    templateError.value = ''
    try {
        if (await command({ action: 'load', layers: cloneDeep(template.layers) })) {
            templatesOpen.value = false
            selected.value = undefined
            pending.value = {}
        }
    } finally {
        templatesBusy.value = false
    }
}

async function removeTemplate(template: GraphicsTemplateDetail) {
    if (!(await confirmDialog({ message: t('graphicsTemplates.deleteConfirm', { name: template.name }) }))) return
    templatesBusy.value = true
    templateError.value = ''
    try {
        await deleteGraphicsTemplate(template.id)
        await loadTemplates()
    } catch (deleteError) {
        templateError.value = String(deleteError)
    } finally {
        templatesBusy.value = false
    }
}

function templateFileLayers(value: unknown): GraphicsTemplateLayer[] | undefined {
    if (!Array.isArray(value) || !value.length) return undefined
    const layers: GraphicsTemplateLayer[] = []
    for (const item of value) {
        if (!item || typeof item !== 'object' || Array.isArray(item)) return undefined
        const nested = 'settings' in item ? (item as { settings?: unknown }).settings : undefined
        const settings = nested && typeof nested === 'object' && !Array.isArray(nested) ? nested : item
        const name = 'name' in item ? (item as { name?: unknown }).name : undefined
        const running = 'running' in item ? (item as { running?: unknown }).running : undefined
        const visible = 'visible' in item ? (item as { visible?: unknown }).visible : undefined
        layers.push({
            ...(typeof name === 'string' && name.trim() ? { name } : {}),
            settings: cloneDeep(settings) as GraphicEvent,
            ...(typeof running === 'boolean' ? { running } : {}),
            ...(typeof visible === 'boolean' ? { visible } : {}),
        })
    }

    return layers
}

async function saveUploadedTemplate(file: File) {
    templatesBusy.value = true
    templateError.value = ''
    try {
        const parsed = JSON.parse(await file.text()) as {
            name?: unknown
            layers?: unknown
            settings?: unknown
        }
        const name =
            (typeof parsed.name === 'string' && parsed.name.trim()) ||
            templateName.value.trim() ||
            file.name.replace(/\.json$/i, '')
        const layers =
            templateFileLayers(parsed.layers) ??
            (parsed.settings && typeof parsed.settings === 'object' && !Array.isArray(parsed.settings)
                ? [{ settings: cloneDeep(parsed.settings) as GraphicEvent }]
                : undefined)
        if (!layers) {
            templateError.value = t('graphicsTemplates.invalidFile')
            return
        }
        await saveGraphicsTemplate(String(name), layers)
        templateName.value = ''
        if (await command({ action: 'load', layers: cloneDeep(layers) })) {
            templatesOpen.value = false
            selected.value = undefined
            pending.value = {}
        } else {
            await loadTemplates()
        }
    } catch (uploadError) {
        templateError.value = String(uploadError)
    } finally {
        templatesBusy.value = false
    }
}

function onUploadPicked(event: Event) {
    const file = (event.target as HTMLInputElement).files?.[0]
    ;(event.target as HTMLInputElement).value = ''
    if (file) void saveUploadedTemplate(file)
}

function edit(id: number) {
    const layer = stageLayers.value.find((item) => item.layer === id)
    if (layer) dialog.value = { mode: 'edit', layer: id, name: layer.name, settings: cloneDeep(layer.settings) }
}

function openSelected() {
    if (selected.value !== undefined) edit(selected.value)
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
    if (!(await confirmDialog({ message: t('graphicsPage.confirmDelete', { name: label }) }))) return
    if (!(await command({ action: 'clear', layer: id }))) return
    if (selected.value === id) selected.value = undefined
    const rest = { ...pending.value }
    delete rest[id]
    pending.value = rest
}

async function clearAll() {
    if (!(await confirmDialog({ message: t('graphicsPage.confirmClearAll') }))) return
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
    clearInterval(timer)
    reset()
})
</script>

<template>
    <div class="w-full max-w-7xl mx-auto grid gap-3">
        <div v-if="error" role="alert" class="alert alert-error alert-soft text-sm">
            <i class="bi-exclamation-octagon" aria-hidden="true" />
            <span>{{ error }}</span>
        </div>
        <div v-if="status && !status.running" role="status" class="alert alert-warning alert-soft text-sm">
            <i class="bi-exclamation-triangle" aria-hidden="true" />
            <span>{{ t('graphicsPage.stopped') }}</span>
        </div>

        <p v-if="!status && !error" role="status" class="text-sm text-base-content/70">
            <span class="loading loading-spinner loading-xs mr-2" />{{ L('loading') }}
        </p>

        <div v-if="status && channel" class="grid gap-4 lg:grid-cols-[20rem_minmax(0,1fr)] items-start">
            <div class="grid gap-2 min-w-0">
                <GraphicLayerList
                    :layers="listed"
                    :selected="selected"
                    :dirty="dirty"
                    :busy="busy"
                    :running="status.running"
                    :can-add="canAddLayer"
                    @select="selected = $event"
                    @add="add"
                    @add-text="addText"
                    @templates="openTemplates"
                    @edit="edit"
                    @remove="remove"
                    @clear-all="clearAll"
                    @command="command"
                    @reorder="reorder"
                />
                <p v-if="!layers.length" class="text-sm text-base-content/70 px-1">{{ L('noLayers') }}</p>
                <p v-else-if="!canAddLayer" class="text-xs text-base-content/60 px-1">
                    {{ L('layerLimit', { max: MAX_LAYERS }) }}
                </p>
            </div>

            <div class="min-w-0 grid gap-3 lg:sticky lg:top-2">
                <GraphicsStage
                    :channel="channel"
                    :canvas="status.canvas"
                    :layers="stageLayers"
                    :selected="selected"
                    @select="selected = $event"
                    @edit="openSelected"
                    @layout="layout"
                />

                <!-- Action card for the selected layer -->
                <div
                    v-if="current"
                    class="grid gap-2 rounded-box border p-3 transition-colors"
                    :class="isDirty ? 'bg-base-200 border-warning/60' : 'bg-base-200/60 border-base-content/10'"
                >
                    <div class="flex flex-wrap items-center gap-2">
                        <span class="font-medium min-w-0 break-words">{{ currentLabel }}</span>
                        <span
                            class="badge badge-sm"
                            :class="current.running ? 'badge-success' : 'badge-ghost'"
                        >
                            {{ current.running ? L('onAir') : L('offAir') }}
                        </span>
                        <span v-if="isDirty" class="badge badge-sm badge-warning">
                            {{ t('graphicsPage.unsaved') }}
                        </span>

                        <span class="flex flex-wrap gap-2 ml-auto">
                            <button
                                type="button"
                                class="btn btn-sm btn-ghost"
                                :disabled="!isDirty"
                                :title="L('discardTip')"
                                @click="discard"
                            >
                                {{ t('graphicsPage.resetEdits') }}
                            </button>
                            <button
                                type="button"
                                class="btn btn-sm"
                                :disabled="busy || !isDirty || !current.running"
                                :title="L('updateTip')"
                                @click="applyLayout('live')"
                            >
                                {{ t('graphicsPage.update') }}
                            </button>
                            <button
                                type="button"
                                class="btn btn-sm btn-primary"
                                :disabled="busy || !isDirty"
                                :title="L('saveTip')"
                                @click="applyLayout('save')"
                            >
                                {{ t('graphicsPage.saveLayer') }}
                            </button>
                            <button
                                type="button"
                                class="btn btn-sm btn-success"
                                :disabled="busy || !status.running"
                                :title="L('takeTip')"
                                @click="applyLayout('take')"
                            >
                                {{ t('graphicsPage.take') }}
                            </button>
                        </span>
                    </div>
                    <p v-if="barHint" class="text-xs text-base-content/70">{{ barHint }}</p>
                    <p v-if="otherDirty" class="text-xs text-warning">
                        {{ L('unsavedOthers', { count: otherDirty }) }}
                    </p>
                </div>

                <div
                    v-else-if="layers.length"
                    class="rounded-box border border-dashed border-base-content/30 p-4 text-center text-sm text-base-content/70"
                >
                    {{ L('selectHint') }}
                    <p v-if="otherDirty" class="text-xs text-warning mt-1">
                        {{ L('unsavedOthers', { count: otherDirty }) }}
                    </p>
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

        <GenericModal
            :show="templatesOpen"
            :title="t('graphicsTemplates.title')"
            :hide-buttons="true"
            :modal-action="closeTemplates"
        >
            <div class="grid gap-4 w-full min-w-[min(28rem,80vw)]">
                <div v-if="templateError" role="alert" class="alert alert-error alert-soft text-sm">
                    {{ templateError }}
                </div>

                <!-- Save the current layers -->
                <section class="grid gap-2">
                    <h4 class="font-medium">{{ L('templateSaveTitle') }}</h4>
                    <p v-if="layers.length" class="text-sm text-base-content/70">
                        {{ t('graphicsTemplates.selectLayers') }}
                    </p>
                    <p v-else class="text-sm text-warning">{{ L('templateNoLayer') }}</p>
                    <div class="flex gap-2 items-end">
                        <label class="fieldset grow">
                            <span>{{ t('graphicsTemplates.name') }}</span>
                            <input
                                v-model="templateName"
                                type="text"
                                class="input input-sm w-full"
                                :placeholder="t('graphicsTemplates.namePlaceholder')"
                                :disabled="!layers.length"
                                @keydown.enter.prevent="saveLayersAsTemplate"
                            />
                        </label>
                        <button
                            type="button"
                            class="btn btn-sm btn-primary"
                            :disabled="templatesBusy || !pickedTemplateLayers.length || !templateName.trim()"
                            :title="t('graphicsTemplates.saveCurrent')"
                            @click="saveLayersAsTemplate"
                        >
                            {{ t('graphicsTemplates.save') }}
                        </button>
                    </div>
                    <div v-if="layers.length" class="rounded-box border border-base-300 p-2 grid gap-1">
                        <div class="flex flex-wrap items-center gap-2 px-1">
                            <span class="text-xs text-base-content/60">
                                {{ t('graphicsTemplates.pickedCount', { picked: pickedTemplateLayers.length, total: listed.length }) }}
                            </span>
                            <span class="flex gap-1 ml-auto">
                                <button
                                    type="button"
                                    class="btn btn-xs btn-ghost"
                                    :disabled="pickedTemplateLayers.length === listed.length"
                                    @click="selectEveryTemplateLayer"
                                >
                                    {{ t('graphicsTemplates.selectAll') }}
                                </button>
                                <button
                                    type="button"
                                    class="btn btn-xs btn-ghost"
                                    :disabled="!pickedTemplateLayers.length"
                                    @click="templateSelection = []"
                                >
                                    {{ t('graphicsTemplates.selectNone') }}
                                </button>
                            </span>
                        </div>
                        <label
                            v-for="layer in listed"
                            :key="layer.layer"
                            class="flex items-center gap-2 rounded-field px-1 py-0.5 hover:bg-base-300/60"
                        >
                            <input
                                type="checkbox"
                                class="checkbox checkbox-sm"
                                :checked="templateSelection.includes(layer.layer)"
                                @change="toggleTemplateLayer(layer.layer, ($event.target as HTMLInputElement).checked)"
                            />
                            <span class="grow min-w-0 truncate">
                                {{ layer.name || t('graphicsPage.unnamedLayer', { id: layer.layer }) }}
                            </span>
                            <span class="text-xs text-base-content/50 truncate max-w-40">
                                {{ layer.settings.source }}
                            </span>
                        </label>
                    </div>
                </section>

                <!-- Saved templates -->
                <section class="grid gap-2 border-t border-base-300 pt-3">
                    <div class="flex items-center justify-between gap-2">
                        <h4 class="font-medium">{{ L('templateSaved') }}</h4>
                        <button
                            type="button"
                            class="btn btn-xs"
                            :disabled="templatesBusy"
                            @click="uploadInput?.click()"
                        >
                            <i class="bi-upload" aria-hidden="true" />{{ L('templateImport') }}
                        </button>
                        <input
                            ref="uploadInput"
                            type="file"
                            accept=".json,application/json"
                            class="hidden"
                            @change="onUploadPicked"
                        />
                    </div>

                    <p v-if="!templates.length" class="text-sm text-base-content/70">
                        {{ templatesBusy ? t('graphicsTemplates.loading') : t('graphicsTemplates.empty') }}
                    </p>
                    <ul v-else class="grid gap-2 max-h-72 overflow-y-auto">
                        <li
                            v-for="template in templates"
                            :key="template.id"
                            class="bg-base-200/60 rounded-box p-2 flex flex-wrap items-center gap-2"
                        >
                            <div class="grow min-w-0">
                                <div class="font-medium truncate">{{ template.name }}</div>
                                <div class="text-xs text-base-content/60">
                                    {{ t('graphicsTemplates.layerCount', { count: template.layers.length }) }}
                                    · {{ formatCreated(template.created) }}
                                </div>
                            </div>
                            <button
                                type="button"
                                class="btn btn-xs btn-primary"
                                :disabled="templatesBusy || !template.layers.length"
                                :title="L('templateApplyTip')"
                                @click="applyTemplate(template)"
                            >
                                {{ t('graphicsTemplates.apply') }}
                            </button>
                            <button
                                type="button"
                                class="btn btn-xs btn-ghost"
                                :title="t('graphicsTemplates.download')"
                                :aria-label="t('graphicsTemplates.download')"
                                @click="downloadGraphicsTemplate(template.id, template.name)"
                            >
                                <i class="bi-download" aria-hidden="true" />
                            </button>
                            <button
                                type="button"
                                class="btn btn-xs btn-ghost text-error"
                                :title="t('graphicsTemplates.delete')"
                                :aria-label="t('graphicsTemplates.delete')"
                                @click="removeTemplate(template)"
                            >
                                <i class="bi-trash" aria-hidden="true" />
                            </button>
                        </li>
                    </ul>
                </section>
            </div>
        </GenericModal>
    </div>
</template>