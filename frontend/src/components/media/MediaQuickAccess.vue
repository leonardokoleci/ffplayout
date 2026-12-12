<script setup lang="ts">
import { useI18n } from 'vue-i18n'
import { nextTick, onMounted, ref, watch } from 'vue'
import { storeToRefs } from 'pinia'

import { useConfig } from '@/stores/config'
import { browseFileSource, useMedia } from '@/stores/media'

const { t } = useI18n()

const mediaStore = useMedia()
const { i } = storeToRefs(useConfig())

const props = defineProps<{
    compact?: boolean
    dropFiles?: (files: File[], targetPath: string) => Promise<void> | void
}>()

/* ---------- helpers ---------- */

const normalize = (path: string) => path.replace(/\\/g, '/')

function folderName(path: string) {
    return normalize(path).split('/').filter(Boolean).slice(-1)[0] || path
}

function parentPath(path: string) {
    const parts = normalize(path).split('/').filter(Boolean)

    return parts.length > 1 ? parts.slice(0, -1).join('/') : ''
}

function openPath(path: string) {
    mediaStore.getTree(normalize(path))
}

function isCurrent(path: string) {
    return normalize(mediaStore.currentPath || '') === normalize(path)
}

// A drive is "active" while the browsed folder lives anywhere below it.
function isActiveDrive(drive: string) {
    const current = normalize(mediaStore.currentPath || '')
    const root = normalize(drive).replace(/\/+$/, '')

    if (!root) return current === '/' || current === ''

    return current === root || current.startsWith(`${root}/`)
}

/* ---------- start folder ---------- */

async function openStart() {
    const start = await mediaStore.initialBrowsePath()

    if (start) {
        openPath(start)
    }
}

onMounted(async () => {
    mediaStore.loadPreferredFolders()
    await openStart()
})

watch([i], openStart)

/* ---------- section visibility (persisted) ---------- */

const showDrives = ref(localStorage.getItem('ffplayout_media_drives') !== '0')
const showFavorites = ref(localStorage.getItem('ffplayout_media_quick_access') !== '0')

function toggleDrives() {
    showDrives.value = !showDrives.value
    localStorage.setItem('ffplayout_media_drives', showDrives.value ? '1' : '0')
}

function toggleFavorites() {
    showFavorites.value = !showFavorites.value
    localStorage.setItem('ffplayout_media_quick_access', showFavorites.value ? '1' : '0')
}

/* ---------- add favorite by path ---------- */

const manualPath = ref('')
const showAdd = ref(false)
const addInput = ref<HTMLInputElement | null>(null)

async function toggleAdd() {
    if (!showFavorites.value) {
        toggleFavorites()
    }

    showAdd.value = !showAdd.value

    if (showAdd.value) {
        await nextTick()
        addInput.value?.focus()
    }
}

async function pinManualPath() {
    const path = normalize(manualPath.value.trim())
    manualPath.value = ''

    if (path && !mediaStore.preferredFolders.includes(path)) {
        await mediaStore.togglePreferredFolder(path)
    }

    showAdd.value = false
}

/* ---------- drop on favorite ---------- */

const dropActivePath = ref('')

function onDragOverQuick(event: DragEvent, path: string) {
    if (event.dataTransfer?.types.includes('Files') || event.dataTransfer?.types.includes('application/json')) {
        event.preventDefault()
        dropActivePath.value = path
    }
}

function onDragLeaveQuick(path: string) {
    if (dropActivePath.value === path) {
        dropActivePath.value = ''
    }
}

async function onDropQuick(event: DragEvent, path: string) {
    dropActivePath.value = ''

    const files = event.dataTransfer?.files

    if (files && files.length && props.dropFiles) {
        await props.dropFiles(Array.from(files), `${path}/`.replace(/\/[/]+/g, '/'))

        return
    }

    const itemData = event.dataTransfer?.getData('application/json')

    if (itemData) {
        const item = JSON.parse(itemData)
        // Search results and extra-root listings carry the full path.
        const source = item.source ?? browseFileSource(mediaStore.folderTree.source, item.name)

        await mediaStore.moveItem(source, path || '/', item.name)
    }
}
</script>

<template>
    <div
        class="bg-base-300 select-none"
        :class="compact ? 'flex min-h-0 flex-col overflow-y-auto' : 'h-full overflow-y-auto'"
    >
        <!-- ===== Drives ===== -->
        <section class="shrink-0">
            <div class="flex items-center px-1" :class="compact ? 'h-6' : 'h-7'">
                <button
                    type="button"
                    class="flex flex-1 items-center gap-1 rounded px-1 h-full text-xs font-semibold text-base-content/70 hover:text-base-content cursor-pointer"
                    @click="toggleDrives"
                >
                    <i class="bi-chevron-right text-[9px] transition-transform" :class="{ 'rotate-90': showDrives }" />
                    <span>{{ t('media.drives') }}</span>
                </button>
            </div>

            <ul v-if="showDrives" class="list-none px-1 pb-1">
                <li
                    v-for="drive in mediaStore.drives"
                    :key="drive"
                    class="flex items-center gap-1.5 rounded px-1.5 cursor-pointer"
                    :class="[
                        compact ? 'h-6 text-xs' : 'h-7 text-sm',
                        isActiveDrive(drive) ? 'bg-primary/15 font-semibold' : 'hover:bg-base-100/60',
                    ]"
                    :title="drive"
                    @click="openPath(drive)"
                >
                    <i class="bi-device-hdd shrink-0 text-base-content/60" />
                    <span class="truncate">{{ normalize(drive) }}</span>
                </li>
            </ul>
        </section>

        <!-- ===== Favorites ===== -->
        <section class="shrink-0 border-t border-base-content/15">
            <div class="flex items-center px-1" :class="compact ? 'h-6' : 'h-7'">
                <button
                    type="button"
                    class="flex flex-1 items-center gap-1 rounded px-1 h-full text-xs font-semibold text-base-content/70 hover:text-base-content cursor-pointer"
                    :title="showFavorites ? t('media.hideQuickAccess') : t('media.showQuickAccess')"
                    @click="toggleFavorites"
                >
                    <i
                        class="bi-chevron-right text-[9px] transition-transform"
                        :class="{ 'rotate-90': showFavorites }"
                    />
                    <span>{{ t('media.quickAccess') }}</span>
                    <span
                        v-if="mediaStore.preferredFolders.length"
                        class="ms-0.5 text-[10px] font-normal tabular-nums text-base-content/40"
                    >
                        {{ mediaStore.preferredFolders.length }}
                    </span>
                </button>
                <button
                    type="button"
                    class="btn btn-ghost btn-square h-5 min-h-0 w-5 p-0 text-base-content/60 hover:text-base-content"
                    :class="{ 'bg-base-100/70': showAdd }"
                    :title="t('media.addFolder')"
                    :aria-label="t('media.addFolder')"
                    @click="toggleAdd"
                >
                    <i :class="showAdd ? 'bi-x-lg' : 'bi-plus-lg'" class="text-xs" />
                </button>
            </div>

            <template v-if="showFavorites">
                <form v-if="showAdd" class="px-2 pb-1" @submit.prevent="pinManualPath">
                    <div class="join w-full">
                        <input
                            ref="addInput"
                            v-model="manualPath"
                            type="text"
                            class="input input-xs join-item w-full min-w-0"
                            :placeholder="t('media.addFolder')"
                            @keydown.esc="showAdd = false"
                        />
                        <button
                            type="submit"
                            class="btn btn-xs btn-primary join-item px-2"
                            :disabled="!manualPath.trim()"
                        >
                            <i class="bi-check-lg" />
                        </button>
                    </div>
                </form>

                <ul v-if="mediaStore.preferredFolders.length" class="list-none px-1 pb-1">
                    <li
                        v-for="path in mediaStore.preferredFolders"
                        :key="path"
                        class="group flex items-center gap-1.5 rounded px-1.5 cursor-pointer"
                        :class="[
                            compact ? 'h-6 text-xs' : 'h-7 text-sm',
                            dropActivePath === path
                                ? 'bg-primary/25 outline-1 -outline-offset-1 outline-dashed outline-primary/70'
                                : isCurrent(path)
                                  ? 'bg-primary/15'
                                  : 'hover:bg-base-100/60',
                        ]"
                        :title="path"
                        @click="openPath(path)"
                        @drop.prevent="onDropQuick($event, path)"
                        @dragover="onDragOverQuick($event, path)"
                        @dragleave="onDragLeaveQuick(path)"
                    >
                        <i class="bi-star-fill shrink-0 text-warning text-[11px]" />
                        <span class="truncate max-w-[75%]" :class="{ 'font-semibold': isCurrent(path) }">
                            {{ folderName(path) }}
                        </span>
                        <span v-if="parentPath(path)" class="flex-1 min-w-0 truncate text-[10px] text-base-content/40">
                            {{ parentPath(path) }}
                        </span>
                        <span v-else class="flex-1" />
                        <button
                            type="button"
                            class="shrink-0 opacity-0 group-hover:opacity-60 hover:opacity-100! focus-visible:opacity-100 cursor-pointer"
                            :title="t('media.unpinFolder')"
                            :aria-label="t('media.unpinFolder')"
                            @click.stop="mediaStore.togglePreferredFolder(path)"
                        >
                            <i class="bi-x-lg text-[10px]" />
                        </button>
                    </li>
                </ul>

                <p v-else-if="!showAdd" class="px-3 pb-2 text-[11px] leading-snug text-base-content/50">
                    {{ t('media.quickAccessHint') }}
                </p>
            </template>
        </section>
    </div>
</template>
