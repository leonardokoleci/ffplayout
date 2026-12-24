<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import VirtualList from 'vue-virtual-sortable'

import { stringFormatter } from '@/composables/helper'
import { multiDragGhost } from '@/composables/multiDragGhost'
import { useSelectionScope } from '@/composables/selectionScope'
import { browseFileSource, useMedia } from '@/stores/media'

const { t } = useI18n()
const { mediaType, secToHMS } = stringFormatter()

defineProps<{
    preview?: (path: string) => Promise<void> | void
}>()

const mediaStore = useMedia()
const { scope: selectionScope, setScope } = useSelectionScope()

// While a search is active the list shows the backend search results
// instead of the current folder listing.
const searching = computed(() => mediaStore.searchQuery !== '' && mediaStore.searchResults !== null)

const activeFolders = computed(() =>
    searching.value ? mediaStore.searchResults!.folders : mediaStore.folderTree.folders,
)

const activeFiles = computed(() => (searching.value ? mediaStore.searchResults!.files : mediaStore.folderTree.files))

// The virtual list reorders through v-model; route it to whichever listing
// is currently shown.
const activeFilesModel = computed({
    get: () => activeFiles.value,
    set: (files) => {
        if (searching.value && mediaStore.searchResults) {
            mediaStore.searchResults.files = files
        } else {
            mediaStore.folderTree.files = files
        }
    },
})

/* ---------- breadcrumb ---------- */

const crumbNav = ref<HTMLElement | null>(null)

// Keep the current (last) crumb visible when the path is longer than the bar.
watch(
    () => mediaStore.crumbs.map((crumb: any) => crumb.path).join('|'),
    async () => {
        await nextTick()

        if (crumbNav.value) {
            crumbNav.value.scrollLeft = crumbNav.value.scrollWidth
        }
    },
)

function goUp() {
    const crumbs = mediaStore.crumbs

    if (crumbs.length > 1) {
        mediaStore.getTree(crumbs[crumbs.length - 2].path)
    }
}

/* ---------- selection ---------- */

// Anchor row for shift-range selection.
let selectionAnchor = ''

// Toolbar toggle: in select mode a plain tap toggles an entry, so touch
// devices and keyboard-less users can build a multi-selection to drag.
const selectionMode = ref(false)

// Folders render above files, so shift ranges follow that combined order.
// A folder and a file cannot share a name within one folder, so plain names
// are enough to tell the entries apart.
function orderedEntryNames(): string[] {
    return [
        ...activeFolders.value.map((folder: any) => folder.name),
        ...activeFiles.value.map((file: any) => file.name),
    ]
}

function isFolderName(name: string): boolean {
    return activeFolders.value.some((folder: any) => folder.name === name)
}

function selectFiles(item: any, event: MouseEvent, isFolder = false) {
    // The preview and pin buttons manage their own actions.
    if ((event.target as HTMLElement).closest('button')) return

    setScope('media')

    // Select mode: a plain tap toggles the entry instead of replacing the
    // selection (files) or opening the folder.
    if (selectionMode.value && !(event.ctrlKey || event.metaKey || event.shiftKey)) {
        selectionAnchor = item.name
        mediaStore.selectedFiles = mediaStore.selectedFiles.includes(item.name)
            ? mediaStore.selectedFiles.filter((name) => name !== item.name)
            : [...mediaStore.selectedFiles, item.name]

        return
    }

    const names = orderedEntryNames()

    if (event.shiftKey && selectionAnchor) {
        const from = names.indexOf(selectionAnchor)
        const to = names.indexOf(item.name)

        if (from >= 0 && to >= 0) {
            const [start, end] = from <= to ? [from, to] : [to, from]
            mediaStore.selectedFiles = names.slice(start, end + 1)
        }

        return
    }

    selectionAnchor = item.name

    if (event.ctrlKey || event.metaKey) {
        mediaStore.selectedFiles = mediaStore.selectedFiles.includes(item.name)
            ? mediaStore.selectedFiles.filter((name) => name !== item.name)
            : [...mediaStore.selectedFiles, item.name]

        return
    }

    if (isFolder) {
        // A plain click keeps opening the folder instead of selecting it.
        openFolder(item)

        return
    }

    mediaStore.selectedFiles = [item.name]
}

/* ---------- paths ---------- */

function folderSource(folder: any) {
    // Root listings have an empty source: the bare name is the folder path.
    return browseFileSource(mediaStore.folderTree.source, folder.name)
}

// Search results carry the full browse source; folder listings only the
// name of the currently browsed folder.
function previewPath(item: any) {
    return searching.value ? item.source : item.name
}

function rowTitle(item: any) {
    return searching.value ? item.source : ''
}

function folderTitle(folder: any) {
    return searching.value ? folder.source : ''
}

// Folder that contains a search hit, shown next to the name so identical
// file names from different folders can be told apart.
function locationOf(item: any) {
    if (!searching.value || !item.source) return ''

    const source = String(item.source).replace(/\\/g, '/')

    return source.endsWith(`/${item.name}`) ? source.slice(0, -(item.name.length + 1)) : source
}

function openFolder(folder: any) {
    setScope('media')
    mediaStore.getTree(folderSource(folder))
}

// Ctrl+A selects every entry of the active listing (folders and files,
// folder or search results), Escape clears the selection. Both only when
// the media list is the last-clicked scope, so the playlist keeps its own
// shortcuts.
function onMediaKeydown(event: KeyboardEvent) {
    const target = event.target as HTMLElement | null

    if (target?.closest('input, textarea, select, [contenteditable]')) return

    if (event.key === 'Escape') {
        if (selectionScope.value === 'media') {
            mediaStore.selectedFiles = []
        }

        return
    }

    if (!(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey) return

    if (event.key.toLowerCase() !== 'a' || selectionScope.value !== 'media') return

    event.preventDefault()
    const names = orderedEntryNames()

    selectionAnchor = names.at(-1) ?? ''
    mediaStore.selectedFiles = names
}

onMounted(() => {
    window.addEventListener('keydown', onMediaKeydown)
})

onBeforeUnmount(() => {
    window.removeEventListener('keydown', onMediaKeydown)
})

function togglePin(folder: any) {
    mediaStore.togglePreferredFolder(folderSource(folder))
}

/* ---------- file type look ---------- */

function typeIcon(name: string) {
    switch (mediaType(name)) {
        case 'audio':
            return 'bi-music-note-beamed text-secondary'
        case 'video':
            return 'bi-film text-primary'
        case 'image':
            return 'bi-file-earmark-image text-success'
        default:
            return 'bi-file-binary text-base-content/50'
    }
}

/* ---------- drag ---------- */

// A drag that starts on a selected row carries the whole selection.
function draggedSelection(item: any) {
    const selected = mediaStore.selectedFiles
        .map((name) => activeFiles.value.find((file: any) => file.name === name))
        .filter((file) => file !== undefined)

    return selected.length > 1 && selected.some((file) => file.name === item.name) ? selected : [item]
}

// Drop targets reject media payloads that carry a uid (that marks playlist
// rows), so only the fields the playlist needs travel in the payload.
function plainMedia(file: any) {
    const entry: any = { name: file.name, duration: file.duration }

    if (file.source !== undefined) entry.source = file.source

    return entry
}

// Same native HTML5 drag flow as the media page: the badge must be in the
// DOM before the browser snapshots the drag image.
function handleDragStart(event: DragEvent, item: any) {
    const selection = draggedSelection(item)

    // Only a drag that carries the whole selection gets the count badge.
    multiDragGhost(event, selection.length, t('player.selectedCount', { n: selection.length }))

    // A multi-selection drag carries the whole selection in the payload, so
    // drops can insert every selected file even across folders.
    const payload =
        selection.length > 1
            ? { ...plainMedia(item), ffplayout_selection: selection.map(plainMedia) }
            : plainMedia(item)

    event.dataTransfer?.setData('application/json', JSON.stringify(payload))
}
</script>

<template>
    <div class="flex flex-col min-h-0">
        <!-- Toolbar: up button, breadcrumb path, item counts -->
        <div
            v-if="mediaStore.crumbs.length"
            class="shrink-0 flex items-center gap-1 h-8 px-1 bg-base-100 border-b border-base-content/15"
        >
            <button
                v-if="mediaStore.crumbs.length > 1"
                type="button"
                class="btn btn-ghost btn-square h-6 min-h-0 w-6 p-0 shrink-0"
                :title="mediaStore.crumbs[mediaStore.crumbs.length - 2].text"
                @click="goUp"
            >
                <i class="bi-arrow-up text-sm" />
            </button>

            <button
                type="button"
                class="btn btn-ghost btn-square h-6 min-h-0 w-6 p-0 shrink-0"
                :class="selectionMode ? 'text-primary' : 'text-base-content/60'"
                :title="t('media.selectMode')"
                :aria-pressed="selectionMode"
                @click="selectionMode = !selectionMode"
            >
                <i class="bi-check2-square text-sm" />
            </button>

            <nav ref="crumbNav" class="flex-1 min-w-0 overflow-x-auto [scrollbar-width:none]">
                <ol class="flex items-center whitespace-nowrap text-xs list-none">
                    <li v-for="(crumb, index) in mediaStore.crumbs" :key="index" class="flex items-center">
                        <i v-if="index > 0" class="bi-chevron-right mx-0.5 text-[9px] text-base-content/30" />
                        <button
                            v-if="index < mediaStore.crumbs.length - 1"
                            type="button"
                            class="rounded px-1 py-0.5 text-base-content/60 hover:bg-base-200 hover:text-base-content cursor-pointer"
                            @click="mediaStore.getTree(crumb.path)"
                        >
                            {{ crumb.text }}
                        </button>
                        <span v-else class="flex items-center gap-1 px-1 py-0.5 font-semibold">
                            <i class="bi-folder2-open text-warning/80" />
                            {{ crumb.text }}
                        </span>
                    </li>
                </ol>
            </nav>

            <div class="shrink-0 flex items-center gap-2 pe-1 text-[11px] tabular-nums text-base-content/50">
                <span v-if="mediaStore.selectedFiles.length" class="font-semibold text-warning">
                    {{ t('player.selectedCount', { n: mediaStore.selectedFiles.length }) }}
                </span>
                <span class="flex items-center gap-1" :title="String(activeFolders.length)">
                    <i class="bi-folder" />{{ activeFolders.length }}
                </span>
                <span class="flex items-center gap-1" :title="String(activeFiles.length)">
                    <i class="bi-files" />{{ activeFiles.length }}
                </span>
            </div>
        </div>

        <div class="flex flex-1 min-h-0 flex-col">
            <!-- Search banner -->
            <div
                v-if="searching"
                class="shrink-0 flex items-center gap-1.5 h-6 px-2 text-xs text-base-content/60 bg-base-200/70 border-b border-base-content/15"
            >
                <i class="bi-search" />
                <span class="truncate">{{ t('media.searchResultsFor', { term: mediaStore.searchQuery }) }}</span>
            </div>

            <VirtualList
                v-if="activeFolders.length > 0 || activeFiles.length > 0"
                id="mediaList"
                v-model="activeFilesModel"
                class="w-full flex-1 min-h-0"
                :data-key="'uid'"
                :disabled="true"
                wrap-tag="ul"
                wrap-class="relative list-none"
                :animation="50"
            >
                <!-- Folders -->
                <template #header>
                    <ul v-if="activeFolders.length" class="list-none border-b border-base-content/15">
                        <li
                            v-for="folder in activeFolders"
                            :key="folder.uid"
                            class="group flex items-center gap-2 h-7 ps-2 pe-1 border-l-2 select-none cursor-pointer odd:bg-base-content/[0.03] hover:bg-base-100/70"
                            :class="
                                mediaStore.selectedFiles.includes(folder.name)
                                    ? 'bg-warning/30! border-warning'
                                    : 'border-transparent'
                            "
                            :title="folderTitle(folder)"
                            @click="selectFiles(folder, $event, true)"
                            @dblclick="selectionMode && openFolder(folder)"
                        >
                            <i class="bi-folder-fill w-4 shrink-0 text-center text-warning/80" />
                            <span class="truncate" :class="searching ? 'max-w-[75%]' : 'flex-1'">
                                {{ folder.name }}
                            </span>
                            <span v-if="searching" class="flex-1 min-w-0 truncate text-[10px] text-base-content/40">
                                {{ locationOf(folder) }}
                            </span>
                            <button
                                type="button"
                                class="shrink-0 flex h-6 w-6 items-center justify-center rounded cursor-pointer hover:bg-base-content/10"
                                :class="
                                    mediaStore.isPreferred(folderSource(folder))
                                        ? 'opacity-100'
                                        : 'opacity-30 hover:opacity-100'
                                "
                                :title="
                                    mediaStore.isPreferred(folderSource(folder))
                                        ? t('media.unpinFolder')
                                        : t('media.pinFolder')
                                "
                                @click.stop="togglePin(folder)"
                            >
                                <i
                                    class="text-xs"
                                    :class="
                                        mediaStore.isPreferred(folderSource(folder))
                                            ? 'bi-star-fill text-warning'
                                            : 'bi-star'
                                    "
                                />
                            </button>
                        </li>
                    </ul>
                </template>

                <!-- Files -->
                <template #item="{ item }">
                    <li
                        :key="item.uid"
                        :data-name="item.name"
                        draggable="true"
                        class="group flex items-center gap-2 h-7 ps-1.5 pe-1 border-l-2 select-none cursor-default odd:bg-base-content/[0.03]"
                        :class="
                            mediaStore.selectedFiles.includes(item.name)
                                ? 'bg-warning/30! border-warning'
                                : 'border-transparent hover:bg-base-100/70'
                        "
                        :title="rowTitle(item)"
                        @dragstart="handleDragStart($event, item)"
                        @click="selectFiles(item, $event)"
                    >
                        <i class="w-4 shrink-0 text-center" :class="typeIcon(item.name)" />
                        <span class="truncate cursor-grab" :class="searching ? 'max-w-[75%]' : 'flex-1'">
                            {{ item.name }}
                        </span>
                        <span v-if="searching" class="flex-1 min-w-0 truncate text-[10px] text-base-content/40">
                            {{ locationOf(item) }}
                        </span>
                        <span class="w-[58px] shrink-0 text-right text-xs tabular-nums text-base-content/70">
                            {{ searching && !item.duration ? '' : secToHMS(item.duration) }}
                        </span>
                        <button
                            type="button"
                            class="shrink-0 flex h-6 w-6 items-center justify-center rounded cursor-pointer opacity-50 group-hover:opacity-100 hover:bg-base-content/15 focus-visible:opacity-100"
                            @click="preview?.(previewPath(item))"
                        >
                            <i class="bi-play-fill" />
                        </button>
                    </li>
                </template>
            </VirtualList>

            <div v-else-if="searching" class="flex flex-col items-center gap-1 px-2 py-6 text-sm text-base-content/50">
                <i class="bi-search text-lg" />
                {{ t('media.searchEmpty') }}
            </div>

            <div v-else class="flex flex-1 items-center justify-center text-3xl text-base-content/15">
                <i class="bi-folder2-open" />
            </div>
        </div>
    </div>
</template>
