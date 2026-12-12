<script setup lang="ts">
// @ts-ignore
import { Splitpanes, Pane } from 'splitpanes'

import { computed, ref, onBeforeUnmount, onMounted, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useWindowSize } from '@vueuse/core'
import { useHead } from '@unhead/vue'

import { useAuth } from '@/stores/auth'
import { useIndex } from '@/stores/index'
import { useConfig } from '@/stores/config'
import { joinBrowsePath, parentBrowsePath, useMedia } from '@/stores/media'

import GenericModal from '@/components/utils/GenericModal.vue'
import VideoPlayer from '@/components/utils/VideoPlayer.vue'
import MediaQuickAccess from '@/components/media/MediaQuickAccess.vue'

import { authFetch } from '@/composables/authFetch'
import { stringFormatter } from '@/composables/helper'
import { createFilePreviewUrl } from '@/composables/fileAccess'
import { multiDragGhost } from '@/composables/multiDragGhost'
import { useFileUpload } from '@/composables/useFileUpload'

const { t } = useI18n()
const { width } = useWindowSize({ initialWidth: 800 })
const authStore = useAuth()
const configStore = useConfig()
const indexStore = useIndex()
const mediaStore = useMedia()
const { toMin, mediaType, dir_file } = stringFormatter()
const {
    uploadTask,
    currentNumber,
    currentProgress,
    overallProgress,
    resetUploadState,
    uploadFiles: uploadFilesComposable,
} = useFileUpload()

const horizontal = ref(false)
const deleteName = ref('')
const recursive = ref(false)
const renameOldName = ref('')
const renameOldPath = ref('')
const renameNewName = ref('')
const renameIsFolder = ref(false)
const previewName = ref('')
const previewUrl = ref('')
const previewSource = ref<{ src: string; type: string }>()
const isVideo = ref(false)
const showDeleteModal = ref(false)
const showPreviewModal = ref(false)
const showRenameModal = ref(false)
const showCreateModal = ref(false)
const showUploadModal = ref(false)
const extensions = ref('')
const extensionsArr = ref([] as string[])
const folderName = ref({} as Folder)
const inputFiles = ref([] as File[])
const fileInputName = ref()
const lastPath = ref('')
const pendingUploadPath = ref<string | null>(null)

document.title = `${t('button.media')} | ffplayout`

onMounted(async () => {
    const config_extensions = configStore.playout.storage.extensions
    let extra_extensions = configStore.channels[configStore.i]?.extra_extensions || []

    if (typeof extra_extensions === 'string') {
        extra_extensions = extra_extensions.split(',')
    }

    extensionsArr.value = [...config_extensions, ...extra_extensions].map((ext) => {
        return `.${ext}`
    })

    extensions.value = extensionsArr.value.join(', ')
})

useHead({
    title: computed(() => t('button.media')),
})

watch([width], () => {
    if (width.value < 640) {
        horizontal.value = true
    } else {
        horizontal.value = false
    }
})

// Anchors the shift-range selection to the last row clicked without modifiers.
let selectionAnchor = ''
let dragSelection: any[] = []

// Ctrl+A selects every file of the current folder, Escape clears the
// selection. Inputs keep the native text shortcuts.
function onMediaPageKeydown(event: KeyboardEvent) {
    const target = event.target as HTMLElement | null

    if (target?.closest('input, textarea, select, [contenteditable]')) return

    if (event.key === 'Escape') {
        mediaStore.selectedFiles = []

        return
    }

    if (!(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey) return

    if (event.key.toLowerCase() !== 'a' || !mediaStore.folderTree.files.length) return

    event.preventDefault()
    selectionAnchor = mediaStore.folderTree.files.at(-1)?.name ?? ''
    mediaStore.selectedFiles = mediaStore.folderTree.files.map((file: any) => file.name)
}

onMounted(() => {
    window.addEventListener('keydown', onMediaPageKeydown)
})

onBeforeUnmount(() => {
    window.removeEventListener('keydown', onMediaPageKeydown)
})

function selectFiles(element: any, event: MouseEvent) {
    // Rename/preview/delete buttons manage their own actions.
    if ((event.target as HTMLElement).closest('button')) return

    const names = mediaStore.folderTree.files.map((file: any) => file.name)

    if (event.shiftKey && selectionAnchor) {
        const from = names.indexOf(selectionAnchor)
        const to = names.indexOf(element.name)

        if (from >= 0 && to >= 0) {
            const [start, end] = from <= to ? [from, to] : [to, from]
            mediaStore.selectedFiles = names.slice(start, end + 1)
        }

        return
    }

    selectionAnchor = element.name

    if (event.ctrlKey || event.metaKey) {
        mediaStore.selectedFiles = mediaStore.selectedFiles.includes(element.name)
            ? mediaStore.selectedFiles.filter((name) => name !== element.name)
            : [...mediaStore.selectedFiles, element.name]
    } else {
        mediaStore.selectedFiles = [element.name]
    }
}

// A drag that starts on a selected row carries the whole selection.
function dragSelectionItems(itemData: any) {
    const selected = mediaStore.selectedFiles
        .map((name) => mediaStore.folderTree.files.find((file: any) => file.name === name))
        .filter((file) => file !== undefined)

    return selected.length > 1 && selected.some((file) => file.name === itemData.name) ? selected : [itemData]
}

function handleDragStart(event: any, itemData: any) {
    dragSelection = dragSelectionItems(itemData)
    // Only a drag that carries the whole selection gets the count badge.
    multiDragGhost(event, dragSelection.length, t('player.selectedCount', { n: dragSelection.length }))
    event.dataTransfer.setData('application/json', JSON.stringify(itemData))
}

function handleDragOver(event: any) {
    event.target.style.fontWeight = 'bold'

    if (event.target.firstChild && event.target.firstChild.classList.contains('bi-folder-fill')) {
        event.target.firstChild.classList.remove('bi-folder-fill')
        event.target.firstChild.classList.add('bi-folder2-open')
    }
}

function handleDragLeave(event: any) {
    if (event.target && event.target.style) {
        event.target.style.fontWeight = null
    }

    if (event.target.firstChild && event.target.firstChild.classList.contains('bi-folder2-open')) {
        event.target.firstChild.classList.remove('bi-folder2-open')
        event.target.firstChild.classList.add('bi-folder-fill')
    }
}

async function handleDrop(event: any, targetFolder: any, isParent: boolean | null) {
    if (event.dataTransfer?.files?.length) {
        let folderPath = targetFolder

        if (isParent) {
            folderPath = joinBrowsePath(parentBrowsePath(mediaStore.folderTree.source), targetFolder.name)
        } else if (isParent === false) {
            folderPath = joinBrowsePath(mediaStore.folderTree.source, targetFolder.name)
        }

        dropUploadFiles(event.dataTransfer.files, `${folderPath}/`.replace(/\/[/]+/g, '/'))

        return
    }

    const itemData = event.dataTransfer?.getData('application/json')

    if (!itemData) {
        return
    }

    const item = JSON.parse(itemData)
    const draggedItems = dragSelection.some((entry) => entry.name === item.name) ? dragSelection : [item]
    dragSelection = []

    const moves = draggedItems
        .map((dragged) => {
            const source = joinBrowsePath(mediaStore.folderTree.source, dragged.name)
            let target

            if (isParent === null) {
                target = joinBrowsePath(targetFolder, dragged.name)
            } else if (isParent) {
                target = joinBrowsePath(
                    parentBrowsePath(mediaStore.folderTree.source),
                    `${targetFolder.name}/${dragged.name}`,
                )
            } else {
                target = joinBrowsePath(mediaStore.folderTree.source, `${targetFolder.name}/${dragged.name}`)
            }

            return { source, target }
        })
        .filter((move) => move.source !== move.target)

    event.target.style.fontWeight = null

    if (event.target.firstChild.classList.contains('bi-folder2-open')) {
        event.target.firstChild.classList.remove('bi-folder2-open')
        event.target.firstChild.classList.add('bi-folder-fill')
    }

    for (const move of moves) {
        try {
            await authFetch<void>(`/api/file/${configStore.channels[configStore.i]?.id}/rename`, {
                method: 'POST',
                headers: { ...configStore.contentType, ...authStore.authHeader },
                body: JSON.stringify({ source: move.source, target: move.target }),
            })
        } catch (e) {
            indexStore.msgAlert('error', `${t('media.moveError')}: ${e}`, 3)
        }
    }

    if (moves.length) {
        mediaStore.getTree(mediaStore.folderTree.source)
    }
}

async function setPreviewData(path: string) {
    /*
        Set path and player options for video preview.
    */
    let fullPath = path
    if (!path.includes('/')) {
        fullPath = joinBrowsePath(mediaStore.folderTree.source, path)
    }

    previewName.value = fullPath.split('/').slice(-1)[0] || ''

    try {
        previewUrl.value = await createFilePreviewUrl(configStore.channels[configStore.i]?.id, fullPath)
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 5)
        return
    }

    const ext = previewName.value.split('.').slice(-1)[0]?.toLowerCase()
    const fileType =
        mediaType(previewName.value) === 'audio'
            ? `audio/${ext}`
            : mediaType(previewName.value) === 'live'
              ? 'application/x-mpegURL'
              : `video/${ext}`

    if (configStore.playout.storage.extensions.includes(`${ext}`)) {
        isVideo.value = true
        previewSource.value = { src: previewUrl.value, type: fileType }
    } else {
        isVideo.value = false
    }
}

async function deleteFileOrFolder(del: boolean) {
    /*
        Delete function, works for files and folders.
    */
    showDeleteModal.value = false

    if (del) {
        await authFetch<void>(`/api/file/${configStore.channels[configStore.i]?.id}/remove`, {
            method: 'POST',
            headers: { ...configStore.contentType, ...authStore.authHeader },
            body: JSON.stringify({ source: deleteName.value, recursive: recursive.value }),
        })
            .then(() => {
                mediaStore.getTree(mediaStore.folderTree.source)
            })
            .catch((e) => {
                indexStore.msgAlert('error', `${t('media.deleteError')}: ${e}`, 5)
            })

        recursive.value = false
    }

    deleteName.value = ''
}

function setRenameValues(path: string, isFolder: boolean) {
    const filepath = dir_file(path)

    renameOldName.value = filepath.file
    renameOldPath.value = filepath.dir
    renameNewName.value = filepath.file
    renameIsFolder.value = isFolder
    showRenameModal.value = true
}

async function renameFile(ren: boolean) {
    /*
        Form submit for file rename request.
    */
    showRenameModal.value = false

    if (ren && renameOldName.value !== renameNewName.value) {
        await authFetch<void>(`/api/file/${configStore.channels[configStore.i]?.id}/rename`, {
            method: 'POST',
            headers: { ...configStore.contentType, ...authStore.authHeader },
            body: JSON.stringify({
                source: `${renameOldPath.value}${renameOldName.value}`,
                target: `${renameOldPath.value}${renameNewName.value}`,
            }),
        })
            .then(() => {
                mediaStore.getTree(mediaStore.folderTree.source)
            })
            .catch((e) => {
                indexStore.msgAlert('error', `${t('media.moveError')}: ${e}`, 3)
            })
    }

    renameOldName.value = ''
    renameOldPath.value = ''
    renameNewName.value = ''
    renameIsFolder.value = false
}

function closePlayer() {
    showPreviewModal.value = false
    isVideo.value = false
}

async function createFolder(create: boolean) {
    showCreateModal.value = false

    if (create) {
        const path = joinBrowsePath(mediaStore.folderTree.source, folderName.value.name)
        lastPath.value = mediaStore.folderTree.source

        if (mediaStore.folderTree.folders.includes(folderName.value)) {
            indexStore.msgAlert('warning', `${t('media.folderExists')}! "${folderName.value.name}"`, 2)

            return
        }

        await authFetch(`/api/file/${configStore.channels[configStore.i]?.id}/create-folder`, {
            method: 'POST',
            headers: { ...configStore.contentType, ...authStore.authHeader },
            body: JSON.stringify({ source: path }),
        })
            .then(() => {
                indexStore.msgAlert('success', t('media.folderCreate'), 2)
            })
            .catch((e: string) => {
                indexStore.msgAlert('error', `${t('media.folderError')}: ${e}`, 3)
                indexStore.alertVariant = 'error'
            })

        mediaStore.getTree(lastPath.value)
    }

    folderName.value = {} as Folder
}

function onFileChange(evt: any) {
    const files = evt.target.files || evt.dataTransfer.files

    if (!files.length) {
        return
    }

    inputFiles.value = files
}

async function uploadFiles(upl: boolean) {
    if (upl) {
        await authStore.inspectToken()
        const targetPath = pendingUploadPath.value ?? mediaStore.crumbs[mediaStore.crumbs.length - 1]?.path ?? ''
        lastPath.value = targetPath

        const filesToUpload = Array.from(inputFiles.value).filter((file) => {
            if (mediaStore.folderTree.files.find((f) => f.name === file.name)) {
                indexStore.msgAlert('warning', t('media.fileExists'), 3)
                return false
            }
            return true
        })

        try {
            await uploadFilesComposable(filesToUpload, {
                buildRequest: (_file, currentIndex, batchCount) => ({
                    url: `/api/file/${configStore.channels[configStore.i]?.id}/upload?path=${encodeURIComponent(
                        targetPath,
                    )}`,
                    headers: authStore.authHeader,
                    method: 'PUT',
                    currentIndex,
                    batchCount,
                }),
            })
        } catch (err: any) {
            indexStore.msgAlert('error', err.message || t('media.folderError'), 3)
        }

        uploadTask.value = 'Done...'

        if (targetPath === mediaStore.currentPath) {
            mediaStore.getTree(lastPath.value)
        }

        setTimeout(() => {
            fileInputName.value = null
            inputFiles.value = []
            pendingUploadPath.value = null
            resetUploadState()
            showUploadModal.value = false
        }, 1500)
    } else {
        fileInputName.value = null
        inputFiles.value = []
        pendingUploadPath.value = null
        resetUploadState()
        showUploadModal.value = false
    }
}

async function dropUploadFiles(files: File[] | FileList, targetPath: string) {
    const accepted = Array.from(files).filter((file) =>
        extensionsArr.value.some((ext) => file.name.toLowerCase().endsWith(ext.toLowerCase())),
    )

    if (!accepted.length) {
        indexStore.msgAlert('warning', t('media.uploadError'), 3)

        return
    }

    pendingUploadPath.value = targetPath
    inputFiles.value = accepted
    showUploadModal.value = true
    uploadTask.value = t('media.uploading')
    await uploadFiles(true)
}

function onPaneDrop(event: DragEvent) {
    if (event.dataTransfer?.files?.length) {
        dropUploadFiles(event.dataTransfer.files, mediaStore.currentPath)
    }
}
</script>
<template>
    <div>
        <div class="h-[calc(100vh-140px)] px-2">
            <div class="flex items-center">
                <nav class="text-sm breadcrumbs px-3 flex-1">
                    <ul @dragover.prevent>
                        <li
                            v-for="(crumb, index) in mediaStore.crumbs"
                            :key="index"
                            @drop="handleDrop($event, crumb.path, null)"
                            @dragover="handleDragOver"
                            @dragleave="handleDragLeave"
                        >
                            <button
                                v-if="mediaStore.crumbs.length > 1 && mediaStore.crumbs.length - 1 > index"
                                @click="mediaStore.getTree(crumb.path)"
                            >
                                <i class="bi-folder-fill me-1" />
                                {{ crumb.text }}
                            </button>
                            <span v-else><i class="bi-folder-fill me-1" /> {{ crumb.text }}</span>
                        </li>
                    </ul>
                </nav>
                <button
                    class="btn btn-sm btn-ghost px-2 me-2"
                    :title="t('media.pinFolder')"
                    @click="mediaStore.togglePreferredFolder(mediaStore.currentPath)"
                >
                    <i
                        class="bi"
                        :class="
                            mediaStore.isPreferred(mediaStore.currentPath) ? 'bi-star-fill text-warning' : 'bi-star'
                        "
                    />
                </button>
            </div>

            <div class="relative h-[calc(100%-34px)] min-h-75 bg-base-100">
                <div v-if="mediaStore.isLoading" class="w-full h-full absolute z-10 flex justify-center bg-base-100/70">
                    <span class="loading loading-spinner loading-lg" />
                </div>
                <Splitpanes :horizontal="horizontal" class="h-full border border-base-content/30 rounded-sm shadow">
                    <Pane
                        min-size="14"
                        max-size="80"
                        size="20"
                        class="h-full bg-base-300"
                        :class="horizontal ? 'rounded-t' : 'rounded-s'"
                    >
                        <MediaQuickAccess :drop-files="dropUploadFiles" />
                    </Pane>
                    <Pane class="h-full bg-base-300!" :class="horizontal ? 'rounded-b' : 'rounded-e'">
                        <div class="relative h-full overflow-y-auto" @drop="onPaneDrop" @dragover.prevent>
                            <table v-if="mediaStore.folderTree.parent" class="table table-zebra table-fixed">
                                <tbody>
                                    <tr
                                        v-for="folder in mediaStore.folderTree.folders"
                                        :key="folder.uid"
                                        class="grid grid-cols-[auto_92px] border-b border-base-content/20"
                                        @drop="handleDrop($event, folder, false)"
                                        @dragover="handleDragOver"
                                        @dragleave="handleDragLeave"
                                    >
                                        <td class="px-2 py-1.5 truncate cursor-pointer">
                                            <a
                                                class="truncate"
                                                @click="
                                                    mediaStore.getTree(
                                                        joinBrowsePath(mediaStore.folderTree.source, folder.name),
                                                    )
                                                "
                                            >
                                                <i class="bi-folder-fill" />
                                                {{ folder.name }}
                                            </a>
                                        </td>
                                        <td class="ps-2 pe-3.5 py-1.5 flex justify-end gap-2">
                                            <button
                                                class="cursor-pointer"
                                                :title="t('media.pinFolder')"
                                                @click="
                                                    mediaStore.togglePreferredFolder(
                                                        joinBrowsePath(mediaStore.folderTree.source, folder.name),
                                                    )
                                                "
                                            >
                                                <i
                                                    class="bi"
                                                    :class="
                                                        mediaStore.isPreferred(
                                                            joinBrowsePath(mediaStore.folderTree.source, folder.name),
                                                        )
                                                            ? 'bi-star-fill text-warning'
                                                            : 'bi-star opacity-40 hover:opacity-100'
                                                    "
                                                />
                                            </button>
                                            <button
                                                class="opacity-30 hover:opacity-100 cursor-pointer"
                                                @click="
                                                    setRenameValues(
                                                        joinBrowsePath(mediaStore.folderTree.source, folder.name),
                                                        true,
                                                    )
                                                "
                                            >
                                                <i class="bi-pencil-square" />
                                            </button>
                                            <button
                                                class="opacity-30 hover:opacity-100 cursor-pointer"
                                                @click="
                                                    ;((showDeleteModal = true),
                                                        (deleteName = joinBrowsePath(
                                                            mediaStore.folderTree.source,
                                                            folder.name,
                                                        )))
                                                "
                                            >
                                                <i class="bi-x-circle-fill" />
                                            </button>
                                        </td>
                                    </tr>
                                    <tr
                                        v-for="(element, index) in mediaStore.folderTree.files"
                                        :id="`file_${index}`"
                                        :key="element.name"
                                        class="grid grid-cols-[auto_170px] border-b border-base-content/20 select-none cursor-default"
                                        draggable="true"
                                        :class="{ 'bg-warning/40!': mediaStore.selectedFiles.includes(element.name) }"
                                        @dragstart="handleDragStart($event, element)"
                                        @click="selectFiles(element, $event)"
                                    >
                                        <td class="px-2 py-1.5 truncate cursor-grab">
                                            <i
                                                v-if="mediaType(element.name) === 'audio'"
                                                class="bi-music-note-beamed"
                                            />
                                            <i v-else-if="mediaType(element.name) === 'video'" class="bi-film" />
                                            <i
                                                v-else-if="mediaType(element.name) === 'image'"
                                                class="bi-file-earmark-image"
                                            />
                                            <i v-else class="bi-file-binary" />

                                            {{ element.name }}
                                        </td>
                                        <td class="px-2 py-1.5 flex">
                                            <button
                                                class="w-7 cursor-pointer"
                                                @click=";((showPreviewModal = true), setPreviewData(element.name))"
                                            >
                                                <i class="bi-play-fill" />
                                            </button>

                                            <div class="inline-block w-20.5">{{ toMin(element.duration) }}</div>

                                            <button
                                                class="w-7 cursor-pointer"
                                                @click="
                                                    setRenameValues(
                                                        joinBrowsePath(mediaStore.folderTree.source, element.name),
                                                        false,
                                                    )
                                                "
                                            >
                                                <i class="bi-pencil-square" />
                                            </button>

                                            <button
                                                class="w-7 opacity-30 hover:opacity-100 cursor-pointer"
                                                @click="
                                                    ;((showDeleteModal = true),
                                                        (deleteName = joinBrowsePath(
                                                            mediaStore.folderTree.source,
                                                            element.name,
                                                        )))
                                                "
                                            >
                                                <i class="bi-x-circle-fill" />
                                            </button>
                                        </td>
                                    </tr>
                                </tbody>
                            </table>
                        </div>
                    </Pane>
                </Splitpanes>
            </div>

            <div class="flex justify-end py-4 pe-2">
                <div class="join">
                    <button
                        class="btn btn-sm btn-primary join-item"
                        :title="t('media.create')"
                        @click="showCreateModal = true"
                    >
                        <i class="bi-folder-plus" />
                    </button>
                    <button
                        class="btn btn-sm btn-primary join-item"
                        :title="t('media.upload')"
                        @click=";((pendingUploadPath = null), (showUploadModal = true))"
                    >
                        <i class="bi-upload" />
                    </button>
                </div>
            </div>
        </div>

        <GenericModal
            :show="showDeleteModal"
            :title="`${t('media.delete')} ${
                extensionsArr.some((suffix) => deleteName.endsWith(suffix)) ? t('media.file') : t('media.folder')
            }`"
            :text="`${t('media.deleteQuestion')}:<br /><strong>${deleteName}</strong>`"
            :modal-action="deleteFileOrFolder"
        >
            <div>
                <input
                    class="input input-sm w-full text-base-content/80!"
                    type="text"
                    :value="dir_file(deleteName).file"
                    disabled
                />
                <div v-if="!extensionsArr.some((suffix) => deleteName.endsWith(suffix))" class="form-control mt-3">
                    <fieldset class="fieldset rounded-box w-full">
                        <label class="fieldset-label text-base-content">
                            <input v-model="recursive" type="checkbox" class="checkbox checkbox-accent" />
                            {{ t('media.recursive') }}
                        </label>
                    </fieldset>
                </div>
            </div>
        </GenericModal>

        <GenericModal
            :show="showPreviewModal"
            :title="`${t('media.preview')}: ${previewName}`"
            :modal-action="closePlayer"
            :hide-buttons="true"
        >
            <div class="w-5xl max-w-full aspect-video">
                <VideoPlayer v-if="isVideo && previewSource" :src="previewSource.src" :type="previewSource.type" />
                <img v-else :src="previewUrl" class="img-fluid" :alt="previewName" />
            </div>
        </GenericModal>

        <GenericModal :show="showRenameModal" :title="t('media.rename')" :modal-action="renameFile">
            <fieldset class="fieldset">
                <legend class="fieldset-legend">
                    {{ renameIsFolder ? t('media.foldername') : t('media.newFile') }}
                </legend>
                <input v-model="renameNewName" type="text" class="input input-sm w-full" />
            </fieldset>
        </GenericModal>

        <GenericModal :show="showCreateModal" :title="t('media.createFolder')" :modal-action="createFolder">
            <fieldset class="fieldset">
                <legend class="fieldset-legend">{{ t('media.foldername') }}</legend>
                <input v-model="folderName.name" type="text" class="input input-sm w-full" />
            </fieldset>
        </GenericModal>

        <GenericModal :show="showUploadModal" :title="t('media.upload')" :modal-action="uploadFiles">
            <div class="w-175 max-w-full">
                <input
                    ref="fileInputName"
                    type="file"
                    class="file-input w-full"
                    :accept="extensions"
                    multiple
                    @change="onFileChange"
                />

                <fieldset class="fieldset">
                    <legend class="fieldset-legend">{{ t('media.current') }}:</legend>
                    <progress class="progress progress-accent" :value="currentProgress" max="100" />
                </fieldset>

                <fieldset class="fieldset">
                    <legend class="fieldset-legend">
                        {{ t('media.overall') }} ({{ currentNumber }}/{{ inputFiles.length }}):
                    </legend>
                    <progress class="progress progress-accent" :value="overallProgress" max="100" />
                </fieldset>

                <fieldset class="fieldset">
                    <legend class="fieldset-legend">{{ t('media.uploading') }}</legend>
                    <input
                        v-model="uploadTask"
                        type="text"
                        class="input input-sm w-full text-base-content/70"
                        disabled
                    />
                </fieldset>
            </div>
        </GenericModal>
    </div>
</template>
