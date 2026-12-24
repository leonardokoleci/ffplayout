<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { watchDebounced } from '@vueuse/core'

import { useMedia } from '@/stores/media'

import MediaQuickAccess from '@/components/media/MediaQuickAccess.vue'
import MediaBrowseList from '@/components/media/MediaBrowseList.vue'

defineProps<{
    preview?: (path: string) => Promise<void> | void
    closable?: boolean
}>()

const emit = defineEmits<{
    close: []
}>()

const { t } = useI18n()

const mediaStore = useMedia()

// List pane visibility is a user choice and survives reloads.
const showList = ref(localStorage.getItem('ffplayout_media_browser_list') !== '0')

function toggleList() {
    showList.value = !showList.value
    localStorage.setItem('ffplayout_media_browser_list', showList.value ? '1' : '0')
}

// Loading the storage root listing; the quick access pane drives the
// initial and per-channel navigation.
watch(
    showList,
    (list) => {
        if (list && !mediaStore.currentPath) {
            mediaStore.getTree('')
        }
    },
    { immediate: true },
)

// Backend-driven recursive name search below the currently browsed folder.
// The query lives in the media store, so a folder navigation (which resets
// it) clears the input too.
const searchTerm = computed({
    get: () => mediaStore.searchQuery,
    set: (value: string) => {
        mediaStore.searchQuery = value
    },
})

watchDebounced(
    () => mediaStore.searchQuery,
    (term) => {
        mediaStore.searchFiles(term)
    },
    { debounce: 400, maxWait: 1200 },
)
</script>
<!--
    Replace ONLY the <template> of MediaBrowser with this one.
    Keep your existing <script setup> untouched.
-->
<template>
    <div class="h-full flex flex-col relative bg-base-300">
        <div v-if="mediaStore.isLoading" class="h-full w-full absolute z-10 flex justify-center bg-base-100/70">
            <span class="loading loading-spinner loading-lg" />
        </div>

        <!-- One compact row: search + list toggle + close (saves ~35px of height) -->
        <div class="shrink-0 flex items-center gap-1 p-1">
            <label class="input input-sm flex items-center gap-1 flex-1 min-w-0">
                <i class="bi-search text-base-content/50" />
                <input v-model="searchTerm" type="search" class="grow min-w-0" :placeholder="t('media.search')" />
                <button
                    v-if="searchTerm"
                    type="button"
                    class="cursor-pointer text-base-content/60 hover:text-base-content"
                    :title="t('media.clearSearch')"
                    :aria-label="t('media.clearSearch')"
                    @click="searchTerm = ''"
                >
                    <i class="bi-x" />
                </button>
            </label>
            <button
                class="btn btn-sm shrink-0"
                :class="showList ? 'btn-primary' : 'btn-ghost'"
                :title="t('media.folderList')"
                :aria-label="t('media.folderList')"
                @click="toggleList"
            >
                <i class="bi-list-ul" />
            </button>
            <button
                v-if="closable"
                class="btn btn-sm btn-ghost shrink-0"
                :title="t('media.closeBrowser')"
                :aria-label="t('media.closeBrowser')"
                @click="emit('close')"
            >
                <i class="bi-x-lg" />
            </button>
        </div>

        <div class="flex-1 min-h-0 flex flex-col">
            <!-- Drives and quick access take only the space their content
                 needs (capped at half the column, and ~5rem on short screens)
                 and scroll internally; the folder list gets the rest -->
            <MediaQuickAccess compact class="shrink-0 min-h-0 max-h-1/2 short:max-h-20 overflow-y-auto" />
            <MediaBrowseList v-if="showList" :preview="preview" class="flex-1 min-h-0" />
        </div>
    </div>
</template>