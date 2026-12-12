<script setup lang="ts">
import dayjs from 'dayjs'
import customParseFormat from 'dayjs/plugin/customParseFormat.js'
import LocalizedFormat from 'dayjs/plugin/localizedFormat.js'
import timezone from 'dayjs/plugin/timezone.js'
import utc from 'dayjs/plugin/utc.js'
import 'dayjs/locale/de'
import 'dayjs/locale/en'
import 'dayjs/locale/es'
import 'dayjs/locale/pt-br'
import 'dayjs/locale/ru'

import VirtualList from 'vue-virtual-sortable'

import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useWindowSize } from '@vueuse/core'
import { storeToRefs } from 'pinia'

dayjs.extend(customParseFormat)
dayjs.extend(LocalizedFormat)
dayjs.extend(timezone)
dayjs.extend(utc)

import { stringFormatter } from '@/composables/helper'
import { flashRows } from '@/composables/rowFlash'
import { useSelectionScope } from '@/composables/selectionScope'
import {
    MEDIA_DRAG_TYPE,
    RUNDOWN_ROW_DRAG_TYPE,
    multiDragGhost,
    nativeDropIndex,
    stopDragScroll,
    updateDragScroll,
} from '@/composables/multiDragGhost'
import { useConfig } from '@/stores/config'
import { useIndex } from '@/stores/index'
import { browseFileSource, useMedia } from '@/stores/media'
import { useRundown, type RundownItemView } from '@/stores/rundown'
import { matchRundownItem, rundownColorClass } from '@/composables/rundownFilter'

const { t } = useI18n()
const { width } = useWindowSize({ initialWidth: 800 })
const configStore = useConfig()
const indexStore = useIndex()
const mediaStore = useMedia()
const rundownStore = useRundown()
const { scope: selectionScope, setScope } = useSelectionScope()
const { secToHMS, filename } = stringFormatter()
const { i } = storeToRefs(useConfig())

const sortContainer = ref()

function beginTime(item: RundownItem) {
    return dayjs(item.begin_epoch * 1000)
        .tz(configStore.timezone)
        .format('HH:mm:ss')
}

function playTime(item: RundownItem) {
    return secToHMS(item.out - item.in)
}

function endsAt(item: RundownItem) {
    return dayjs(item.end_epoch * 1000)
        .tz(configStore.timezone)
        .format('HH:mm:ss')
}

function colorTitle(color: string) {
    return t(`player.color${color.charAt(0).toUpperCase()}${color.slice(1)}`)
}

const props = defineProps({
    editItem: {
        type: Function,
        default() {
            return ''
        },
    },
    preview: {
        type: Function,
        default() {
            return ''
        },
    },
    search: {
        type: String,
        default: '',
    },
    colorFilter: {
        type: String,
        default: '',
    },
    follow: {
        type: Boolean,
        default: false,
    },
})

// Row visibility under the toolbar search box and color filter. Hidden rows
// keep their list index, so drag anchors, drop indices and scrollToIndex all
// stay aligned with the store order.
const rowVisible = computed(() =>
    rundownStore.items.map((item) => matchRundownItem(item, props.search, props.colorFilter)),
)
const visibleCount = computed(() => rowVisible.value.filter(Boolean).length)
const filtering = computed(() => props.search.trim() !== '' || props.colorFilter !== '')

onMounted(() => {
    setScope('rundown')
    window.addEventListener('keydown', onRundownKeydown)

    setTimeout(() => {
        void rundownStore.fetchQueue()
    }, 150)
})

onBeforeUnmount(() => {
    window.removeEventListener('keydown', onRundownKeydown)
})

watch(i, () => {
    clipboardItems.value = []
    clipboardMode.value = ''
    setTimeout(() => {
        rundownStore.fetchQueue()
    }, 800)
})

function scrollTo(index: number) {
    sortContainer.value?.scrollToIndex(index)
}

defineExpose({
    scrollTo,
})

// Follow the live item, but only while the operator asked for it: enabling
// the toolbar toggle jumps to the live row right away, and every cursor move
// (auto-advance, jump) keeps it in view. Off by default, so the queue never
// scrolls away from what the operator is reading. Row drags suspend it.
let dragging = false

function scrollToHead() {
    const index = rundownStore.headIndex

    if (index >= 0) void nextTick(() => scrollTo(index))
}

watch(
    () => rundownStore.headItemId,
    () => {
        if (props.follow && !dragging) scrollToHead()
    },
)

watch(
    () => props.follow,
    (enabled) => {
        if (enabled) scrollToHead()
    },
)

// Anchors the shift-range selection to the last row pressed without modifiers.
const selectedUids = ref<string[]>([])
let selectionAnchorUid = ''
let pendingCollapse = false

// Selection happens on mousedown, not click: on draggable rows the browser
// suppresses click when the pointer moves slightly, which would otherwise
// swallow the selection.
function selectRundownRow(index: number, event: MouseEvent) {
    if (event.button !== 0) return

    if ((event.target as HTMLElement).closest('button, input')) return

    setScope('rundown')

    const item = rundownStore.items[index]

    if (!item) return

    pendingCollapse = false

    if (event.shiftKey && selectionAnchorUid) {
        const from = rundownStore.items.findIndex((entry) => entry.uid === selectionAnchorUid)
        const to = index

        if (from >= 0) {
            const [start, end] = from <= to ? [from, to] : [to, from]
            selectedUids.value = rundownStore.items.slice(start, end + 1).map((entry) => entry.uid)
        }

        return
    }

    selectionAnchorUid = item.uid

    if (event.ctrlKey || event.metaKey) {
        selectedUids.value = selectedUids.value.includes(item.uid)
            ? selectedUids.value.filter((uid) => uid !== item.uid)
            : [...selectedUids.value, item.uid]

        return
    }

    if (!selectedUids.value.includes(item.uid)) {
        selectedUids.value = [item.uid]

        return
    }

    // Pressing an already selected row keeps the whole selection so the
    // drag can carry it; only a plain click without drag collapses it.
    pendingCollapse = true
}

// Click fires only when the press did not turn into a drag.
function onRowClick(index: number) {
    if (!pendingCollapse) return

    pendingCollapse = false

    const item = rundownStore.items[index]

    if (item) selectedUids.value = [item.uid]
}

async function deleteSelectedRows() {
    const ids = rundownStore.items.filter((item) => selectedUids.value.includes(item.uid)).map((item) => item.id)

    try {
        await rundownStore.deleteItems(ids)
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 4)
        await rundownStore.fetchQueue()

        return
    }

    selectedUids.value = []
    selectionAnchorUid = ''
}

function onRundownKeydown(event: KeyboardEvent) {
    const target = event.target as HTMLElement | null

    if (target?.closest('input, textarea, select, [contenteditable], button')) return

    // Keyboard shortcuts only act on the list the user last clicked, so the
    // media browser and the rundown do not fight over them.
    if (selectionScope.value !== 'rundown') return

    if (event.key === 'Escape') {
        selectedUids.value = []
        selectionAnchorUid = ''

        return
    }

    if (event.ctrlKey || event.metaKey) {
        const key = event.key.toLowerCase()

        if (key === 'a' && rundownStore.items.length) {
            event.preventDefault()
            selectionAnchorUid = rundownStore.items.at(-1)?.uid ?? ''
            selectedUids.value = rundownStore.items.map((entry) => entry.uid)
        } else if (key === 'c' && copySelected()) {
            event.preventDefault()
        } else if (key === 'x' && cutSelected()) {
            event.preventDefault()
        } else if (key === 'v' && clipboardItems.value.length) {
            event.preventDefault()
            void insertCopies(clipboardItems.value, true)
        } else if (key === 'd' && selectedUids.value.length) {
            event.preventDefault()
            const rows = rundownStore.items.filter((item) => selectedUids.value.includes(item.uid))

            void insertCopies(rows, false)
        }
    } else if (event.key === 'ArrowUp') {
        event.preventDefault()
        moveSelection(-1)
    } else if (event.key === 'ArrowDown') {
        event.preventDefault()
        moveSelection(1)
    } else if (event.key === 'Enter') {
        event.preventDefault()
        takeSelectedRow()
    } else if (event.key === 'Delete' && selectedUids.value.length) {
        deleteSelectedRows()
        event.preventDefault()
    }
}

// Move the single-row selection to the next visible row in the given
// direction, skipping rows hidden by the current filter.
function moveSelection(step: number) {
    const visible = rowVisible.value

    if (!visible.some(Boolean)) return

    const anchorIndex = rundownStore.items.findIndex((entry) => entry.uid === selectionAnchorUid)
    let index = anchorIndex >= 0 ? anchorIndex : step > 0 ? -1 : visible.length

    do {
        index += step
    } while (index >= 0 && index < visible.length && !visible[index])

    if (index < 0 || index >= visible.length) return

    const item = rundownStore.items[index]

    selectionAnchorUid = item.uid
    selectedUids.value = [item.uid]
    scrollTo(index)
}

// Take the selected row: jump the playout cursor to it.
function takeSelectedRow() {
    const item = rundownStore.items.find((entry) => entry.uid === selectionAnchorUid)

    if (!item || item.id === rundownStore.headItemId) return

    void jumpTo(item)
}

// Clipboard for copy/cut/paste of selected rows. Rows are recreated on the
// server on paste; a cut is a copy that deletes the originals right away.
const clipboardItems = ref<RundownItemView[]>([])
const clipboardMode = ref<'' | 'copy' | 'cut'>('')

function copySelected(): boolean {
    const rows = rundownStore.items.filter((item) => selectedUids.value.includes(item.uid))

    if (!rows.length) return false

    clipboardItems.value = rows.map((row) => ({ ...row }))
    clipboardMode.value = 'copy'

    return true
}

function cutSelected(): boolean {
    if (!copySelected()) return false

    clipboardMode.value = 'cut'
    void deleteSelectedRows()

    return true
}

// Recreate the given rows server-side: a paste inserts the clipboard, the
// duplicate action (Ctrl+D) a snapshot of the selection. The anchor is the
// last selected row, resolved against the refreshed queue after every insert
// so chained rows land in order. `finishCut` empties the clipboard after a
// cut was pasted.
async function insertCopies(rows: RundownItemView[], finishCut: boolean) {
    if (!rows.length) return

    let anchorUid: string | null = null
    let anchorAtEnd = true
    const freshUids: string[] = []

    const lastSelected = selectedUids.value.at(-1)

    if (lastSelected) {
        const index = rundownStore.items.findIndex((entry) => entry.uid === lastSelected)

        if (index >= 0) {
            anchorUid = rundownStore.items[index].uid
            anchorAtEnd = false
        }
    }

    try {
        for (const item of rows) {
            const after = anchorAtEnd
                ? null
                : (rundownStore.items.find((entry) => entry.uid === anchorUid)?.position ?? -1)

            const knownIds = new Set(rundownStore.items.map((entry) => entry.id))

            await rundownStore.addItem({
                source: item.source,
                // The backend payload names the in point "seek"; sending the
                // row's "in" as-is would silently drop the trim point.
                seek: item.in,
                out: item.out,
                duration: item.duration,
                title: item.title,
                ad: item.ad,
                custom_filter: item.custom_filter,
                audio: item.audio,
                note: item.note ?? undefined,
                color: item.color ?? undefined,
                after_position: after,
            })

            const fresh = rundownStore.items.find((entry) => !knownIds.has(entry.id))

            if (fresh) {
                anchorUid = fresh.uid
                anchorAtEnd = false
                freshUids.push(fresh.uid)
            } else {
                anchorAtEnd = true
            }
        }

        flashRows(freshUids)
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 4)
        await rundownStore.fetchQueue()
    }

    if (finishCut && clipboardMode.value === 'cut') {
        clipboardItems.value = []
        clipboardMode.value = ''
    }
}

// Native HTML5 drag state for the insertion indicator. The hint class is
// set directly on the row element: routing it through a reactive ref would
// re-render every visible row on each dragover event and stutter the drag.
let hintRow: HTMLElement | null = null
let hintAbove = false

function clearDropHint() {
    hintRow?.classList.remove('playlist-drop-above', 'playlist-drop-below')
    hintRow = null
}

// A drag that starts on a selected row carries the whole selection.
function draggedRows(item: RundownItemView) {
    return selectedUids.value.length > 1 && selectedUids.value.includes(item.uid)
        ? rundownStore.items.filter((entry) => selectedUids.value.includes(entry.uid))
        : [item]
}

// Same native HTML5 drag flow as the media browsers: the badge must be in
// the DOM before the browser snapshots the drag image.
function handleRowDragStart(event: DragEvent, item: RundownItemView) {
    dragging = true

    const selection = draggedRows(item)

    // Only a drag that carries the whole selection gets the count badge.
    multiDragGhost(event, selection.length, t('player.selectedCount', { n: selection.length }))
    event.dataTransfer?.setData(RUNDOWN_ROW_DRAG_TYPE, JSON.stringify(selection.map((entry) => entry.id)))
}

function handleRowDragEnd() {
    dragging = false
    stopDragScroll()
    clearDropHint()
}

// Only rundown rows and media browser drags are accepted here; OS file
// drops keep the browser default behavior.
function onNativeDragOver(event: DragEvent) {
    const types = event.dataTransfer?.types

    if (!types?.includes(MEDIA_DRAG_TYPE) && !types?.includes(RUNDOWN_ROW_DRAG_TYPE)) {
        stopDragScroll()

        return
    }

    event.preventDefault()
    updateDragScroll(event)

    const target = document.elementFromPoint(event.clientX, event.clientY)
    const row = target instanceof Element ? target.closest<HTMLElement>('li') : null

    if (!row) {
        clearDropHint()

        return
    }

    const rect = row.getBoundingClientRect()
    const above = event.clientY <= rect.top + rect.height / 2

    if (row === hintRow && above === hintAbove) return

    clearDropHint()

    row.classList.add(above ? 'playlist-drop-above' : 'playlist-drop-below')
    hintRow = row
    hintAbove = above
}

function onNativeDragLeave(event: DragEvent) {
    if (event.target === event.currentTarget) {
        stopDragScroll()
        clearDropHint()
    }
}

async function insertSources(sources: any[], index: number) {
    // The whole block is inserted in one request, landing consecutively
    // after the row before the drop point (-1 prepends, null appends at
    // the end when the drop is below the last row).
    const anchorAtEnd = index >= rundownStore.items.length
    const after = anchorAtEnd ? null : (rundownStore.items[index - 1]?.position ?? -1)

    const payloads = sources.map((file) => ({
        source: file.source ?? browseFileSource(mediaStore.folderTree.source, file.name),
        out: file.duration || undefined,
        duration: file.duration || undefined,
    }))

    const knownIds = new Set(rundownStore.items.map((entry) => entry.id))

    try {
        await rundownStore.addItems(payloads, after)
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 4)
        await rundownStore.fetchQueue()

        return
    }

    flashRows(rundownStore.items.filter((entry) => !knownIds.has(entry.id)).map((entry) => entry.uid))
}

// Move the dragged rows to the pointer position on the server, keeping
// their order: each row is anchored right after the previously moved row.
async function reorderRows(event: DragEvent) {
    const ids: number[] = JSON.parse(event.dataTransfer?.getData(RUNDOWN_ROW_DRAG_TYPE) ?? '[]')

    if (!ids.length) return

    const draggedSet = new Set(ids.map((id) => String(id)))
    const index = nativeDropIndex(event, rundownStore.items)

    // Anchor at the nearest row before the drop point that is not part of
    // the drag itself; the anchor is a row uid, resolved against the
    // refreshed queue before every move. For a drop at or below the end the
    // walk-back ends at the last row outside the drag, so the block lands
    // there. A move with no anchor at all (whole queue dragged) goes on top.
    let anchorUid: string | null = null

    for (let i = index - 1; i >= 0; i--) {
        const row = rundownStore.items[i]

        if (row && !draggedSet.has(row.uid)) {
            anchorUid = row.uid

            break
        }
    }

    try {
        for (const id of ids) {
            const after = anchorUid ? (rundownStore.items.find((entry) => entry.uid === anchorUid)?.position ?? -1) : -1

            await rundownStore.moveItem(id, after)

            anchorUid = String(id)
        }

        flashRows(ids.map((id) => String(id)))
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 4)
        await rundownStore.fetchQueue()
    }
}

// Native HTML5 drops: rundown row drags move the row on the server, media
// browser drags insert the dragged files at the pointer position.
async function onNativeDrop(event: DragEvent) {
    const types = event.dataTransfer?.types
    stopDragScroll()
    clearDropHint()

    if (types?.includes(RUNDOWN_ROW_DRAG_TYPE)) {
        await reorderRows(event)

        return
    }

    if (!types?.includes(MEDIA_DRAG_TYPE)) return

    const itemData = event.dataTransfer?.getData(MEDIA_DRAG_TYPE)

    if (!itemData) return

    const item = JSON.parse(itemData)

    if (item.uid !== undefined) return

    // A drag that starts on a selected row carries the whole selection:
    // either in the payload (search results) or via the store selection
    // (folder listing).
    const multiSelect = mediaStore.selectedFiles.length > 1 && mediaStore.selectedFiles.includes(item.name)
    const sources =
        item.ffplayout_selection ??
        (multiSelect
            ? mediaStore.folderTree.files.filter((file: any) => mediaStore.selectedFiles.includes(file.name))
            : [item])

    try {
        await insertSources(sources, nativeDropIndex(event, rundownStore.items))
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 4)
        await rundownStore.fetchQueue()
    }
}

async function deleteRundownItem(item: RundownItem) {
    try {
        await rundownStore.deleteItem(item.id)
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 4)
        await rundownStore.fetchQueue()
    }
}

async function jumpTo(item: RundownItem) {
    try {
        await rundownStore.jumpTo(item.id)
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 4)
        await rundownStore.fetchQueue()
    }
}
</script>
<style>
#sort-container .timeHidden {
    display: none !important;
}

/*
    Native drop position indicator
*/
.playlist-drop-above {
    box-shadow: inset 0 2px 0 0 #84cc16 !important;
}

.playlist-drop-below {
    box-shadow: inset 0 -2px 0 0 #84cc16 !important;
}
</style>
<template>
    <div class="relative w-full h-full bg-base-300! rounded-e flex flex-col">
        <div v-if="rundownStore.isLoading" class="w-full h-full absolute z-2 flex justify-center bg-base-100/70">
            <span class="loading loading-spinner loading-lg" />
        </div>

        <div
            class="shrink-0 grid grid-cols-[85px_auto_85px_85px] 2md:grid-cols-[85px_auto_85px_85px_85px_85px_85px_85px_85px] bg-base-100 border-b border-base-content/30 rounded-tr-lg py-2 text-sm font-bold text-base-content/70"
        >
            <div class="px-3">
                {{ t('player.start') }}
            </div>
            <div>
                {{ t('player.file') }}
            </div>
            <div class="px-2 text-center">
                {{ t('player.play') }}
            </div>
            <div class="px-2 hidden 2md:block text-center">
                {{ t('player.play') }}
            </div>
            <div class="px-2 hidden 2md:block text-center">
                {{ t('player.in') }}
            </div>
            <div class="px-2 hidden 2md:block text-center">
                {{ t('player.out') }}
            </div>
            <div class="px-2 hidden 2md:block text-center">
                {{ t('player.jump') }}
            </div>
            <div class="px-2 text-center">
                {{ t('player.edit') }}
            </div>
            <div class="px-2 hidden 2md:block text-center">
                {{ t('player.delete') }}
            </div>
        </div>

        <!-- Native drops and drag-over indicator for row and media drags;
             the sortable drop event of VirtualList is not used anymore. -->
        <div
            id="rundown-container"
            class="min-h-0 flex-1"
            @dragover="onNativeDragOver"
            @dragleave="onNativeDragLeave"
            @drop="onNativeDrop"
        >
            <VirtualList
                id="sort-container"
                ref="sortContainer"
                v-model="rundownStore.items"
                class="h-full"
                :data-key="'uid'"
                :disabled="true"
                wrap-tag="ul"
                wrap-class="relative list-none text-sm"
                :tableMode="false"
                :animation="100"
            >
                <template #header>
                    <div v-if="rundownStore.items.length === 0" class="is-empty relative">
                        <div class="absolute text-8xl text-base-content/40 text-center w-full mt-10">
                            <i class="bi-box-arrow-in-down" />
                        </div>
                    </div>
                    <div
                        v-else-if="filtering && visibleCount === 0"
                        class="relative py-8 text-center text-base-content/60"
                    >
                        {{ t('player.noMatches') }}
                    </div>
                </template>
                <template #item="{ item, index }">
                    <li
                        :id="item.uid"
                        :key="item.uid"
                        draggable="true"
                        class="grid grid-cols-[85px_auto_85px_85px] 2md:grid-cols-[85px_auto_85px_85px_85px_85px_85px_85px_85px] odd:bg-base-200 border-b border-base-content/20 duration-500 transition-colors py-2 select-none cursor-default"
                        :class="{
                            'bg-lime-500/30!': item.id === rundownStore.headItemId,
                            'bg-warning/40!': selectedUids.includes(item.uid),
                            'text-base-content/60': item.played,
                            'text-base-content/40': item.ad,
                            'hidden!': !rowVisible[index],
                        }"
                        @dragstart="handleRowDragStart($event, item)"
                        @dragend="handleRowDragEnd"
                        @mousedown="selectRundownRow(index, $event)"
                        @click="onRowClick(index)"
                    >
                        <div class="px-3 text-left">
                            {{ beginTime(item) }}
                        </div>
                        <div class="text-left min-w-0" :class="{ 'handle cursor-grab': width > 768 }">
                            <div class="flex items-center gap-1 min-w-0">
                                <i
                                    v-if="item.color"
                                    class="bi-circle-fill shrink-0"
                                    :class="rundownColorClass(item.color)"
                                    :title="colorTitle(item.color)"
                                />
                                <span class="truncate">{{ item.title || filename(item.source) }}</span>
                                <i
                                    v-if="item.audio"
                                    class="bi-music-note-beamed shrink-0"
                                    :title="`${t('player.audio')}: ${filename(item.audio)}`"
                                />
                            </div>
                            <div v-if="item.note" class="truncate text-xs text-base-content/60">
                                {{ item.note }}
                            </div>
                        </div>
                        <div class="text-center hover:text-base-content/70">
                            <button class="cursor-pointer" @click="preview(item.source)">
                                <i class="bi-play-fill" />
                            </button>
                        </div>
                        <div class="text-center hidden 2md:block">{{ playTime(item) }}</div>
                        <div class="text-center hidden 2md:block">
                            {{ secToHMS(item.in) }}
                        </div>
                        <div class="text-center hidden 2md:block">
                            {{ secToHMS(item.out) }}
                        </div>
                        <div class="text-center hidden 2md:block hover:text-base-content/70">
                            <button
                                v-if="item.id !== rundownStore.headItemId"
                                class="cursor-pointer"
                                :title="t('player.jump')"
                                @click="jumpTo(item)"
                            >
                                <i class="bi-box-arrow-in-right" />
                            </button>
                            <i
                                v-else
                                class="bi-broadcast text-lime-600"
                                :title="`${t('player.onAir')} · ${t('player.endsAt')} ${endsAt(item)}`"
                            />
                        </div>
                        <div class="text-center hover:text-base-content/70">
                            <button class="cursor-pointer" @click="editItem(item.id)">
                                <i class="bi-pencil-square" />
                            </button>
                        </div>
                        <div
                            class="text-center hidden 2md:block justify-center text-base-content/80 hover:text-base-content/60"
                        >
                            <button class="cursor-pointer" @click="deleteRundownItem(item)">
                                <i class="bi-x-circle-fill" />
                            </button>
                        </div>
                    </li>
                </template>
            </VirtualList>
        </div>
    </div>
</template>
