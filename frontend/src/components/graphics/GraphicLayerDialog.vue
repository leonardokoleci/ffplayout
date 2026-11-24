<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue'
import { cloneDeep } from 'es-toolkit/object'
import { useI18n } from 'vue-i18n'
import { validateGraphicEvents, type GraphicEvent } from '@/composables/playlistGraphics'
import type { BrowserLoader } from '@/composables/fileBrowser'
import PlaylistGraphicsEditor from './PlaylistGraphicsEditor.vue'

/** Add / edit dialog for one layer. Position and size are set in the stage, not here. */
const props = defineProps<{
    show: boolean
    title: string
    channel: number
    canvas: [number, number]
    load: BrowserLoader
    initialName: string
    initialSettings: GraphicEvent
    fixedLayer?: boolean
    busy: boolean
    running: boolean
}>()
const emit = defineEmits<{
    close: []
    save: [value: { action: 'save' | 'take'; name: string; settings: GraphicEvent }]
}>()
const { t } = useI18n()
const dialog = ref<HTMLDialogElement>()
const name = ref('')
const draft = ref<GraphicEvent[]>([])
const valid = computed(() => draft.value.length > 0 && validateGraphicEvents(draft.value).length === 0)

watch(
    () => props.show,
    async (open) => {
        if (open) {
            name.value = props.initialName
            draft.value = [cloneDeep(props.initialSettings)]
            await nextTick()
            if (!dialog.value?.open) dialog.value?.showModal()
        } else if (dialog.value?.open) {
            dialog.value.close()
        }
    },
    { immediate: true, flush: 'post' },
)

function submit(action: 'save' | 'take') {
    emit('save', { action, name: name.value, settings: draft.value[0] })
}
</script>

<template>
    <dialog ref="dialog" class="modal" @close="show && emit('close')" @cancel.prevent="emit('close')">
        <div class="modal-box w-11/12 max-w-3xl">
            <h3 class="font-bold text-lg mb-2">{{ title }}</h3>
            <fieldset v-if="show && draft.length" :disabled="busy" class="min-w-0">
                <label class="fieldset">
                    <span>{{ t('graphicsPage.layerName') }}</span>
                    <input v-model="name" maxlength="200" class="input input-sm w-full" />
                </label>
                <PlaylistGraphicsEditor
                    v-model="draft"
                    :channel="channel"
                    :canvas-override="canvas"
                    :load="load"
                    :duration="31536000"
                    manual
                    embedded
                    hide-position-editor
                    :fixed-layer="fixedLayer"
                />
                <p class="text-xs text-base-content/70 mb-3">{{ t('graphicsPage.saveHelp') }}</p>
            </fieldset>
            <div class="modal-action">
                <button type="button" class="btn btn-sm btn-ghost" @click="emit('close')">
                    {{ t('graphicsPage.cancel') }}
                </button>
                <button type="button" class="btn btn-sm btn-primary" :disabled="busy || !valid" @click="submit('save')">
                    {{ t('graphicsPage.saveLayer') }}
                </button>
                <button
                    type="button"
                    class="btn btn-sm btn-success"
                    :disabled="busy || !valid || !running"
                    @click="submit('take')"
                >
                    {{ t('graphicsPage.take') }}
                </button>
            </div>
        </div>
        <div class="modal-backdrop" @click="emit('close')" />
    </dialog>
</template>
