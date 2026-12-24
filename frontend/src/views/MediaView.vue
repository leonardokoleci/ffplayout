<script setup lang="ts">
// @ts-ignore
import { Splitpanes, Pane } from 'splitpanes'

import { computed, nextTick, ref, onBeforeUnmount, onMounted, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useDebounceFn, useWindowSize } from '@vueuse/core'
import { useHead } from '@unhead/vue'

import { useAuth } from '@/stores/auth'
import { useIndex } from '@/stores/index'
import { useConfig } from '@/stores/config'
import { joinBrowsePath, parentBrowsePath, useMedia } from '@/stores/media'
import type { ClipboardItem } from '@/stores/media'

import GenericModal from '@/components/utils/GenericModal.vue'
import VideoPlayer from '@/components/utils/VideoPlayer.vue'
import MediaQuickAccess from '@/components/media/MediaQuickAccess.vue'
import TransferPanel from '@/components/media/TransferPanel.vue'

import { authFetch } from '@/composables/authFetch'
import { stringFormatter } from '@/composables/helper'
import { createFilePreviewUrl } from '@/composables/fileAccess'
import { multiDragGhost } from '@/composables/multiDragGhost'
import { useFileUpload } from '@/composables/useFileUpload'
import { useTransfers } from '@/composables/useTransfers'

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
    uploading,
    cancelled: uploadCancelled,
    resetUploadState,
    cancelUpload,
    uploadFiles: uploadFilesComposable,
} = useFileUpload()

const { transfers, startTransfer, refreshTransfers } = useTransfers()

const horizontal = ref(false)
const recursive = ref(false)
const deleteQueue = ref([] as string[])
// Toolbar toggle: in select mode a plain tap toggles an entry, so touch
// devices and keyboard-less users can build a multi-selection.
const selectionMode = ref(false)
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
const contextMenu = ref({
    show: false,
    x: 0,
    y: 0,
    item: null as any,
    isFolder: false,
})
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
// selection, Delete and F2 act on the selection, Ctrl+C/X/V drive the
// clipboard. Inputs keep the native text shortcuts.
function onMediaPageKeydown(event: KeyboardEvent) {
    const target = event.target as HTMLElement | null

    if (target?.closest('input, textarea, select, [contenteditable]')) return

    if (event.key === 'Escape') {
        mediaStore.selectedFiles = []
        closeContextMenu()

        return
    }

    // Alt+Left/Right walk the folder history, like in a file manager.
    if (event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey) {
        if (event.key === 'ArrowLeft') {
            event.preventDefault()
            mediaStore.goBack()

            return
        }

        if (event.key === 'ArrowRight') {
            event.preventDefault()
            mediaStore.goForward()

            return
        }
    }

    const hasSelection = mediaStore.selectedFiles.length > 0

    if (event.key === 'Delete' && hasSelection) {
        event.preventDefault()
        requestDelete(selectionPaths())

        return
    }

    if (event.key === 'F2' && mediaStore.selectedFiles.length === 1) {
        event.preventDefault()
        setRenameValues(
            joinBrowsePath(mediaStore.folderTree.source, mediaStore.selectedFiles[0]),
            isFolderName(mediaStore.selectedFiles[0]),
        )

        return
    }

    if (!(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey) return

    switch (event.key.toLowerCase()) {
        case 'a': {
            const names = orderedEntryNames()

            if (!names.length) return

            event.preventDefault()
            selectionAnchor = names.at(-1) ?? ''
            mediaStore.selectedFiles = names

            return
        }
        case 'c':
            if (hasSelection) {
                event.preventDefault()
                mediaStore.setClipboard('copy', selectionItems())
            }

            return
        case 'x':
            if (hasSelection) {
                event.preventDefault()
                mediaStore.setClipboard('cut', selectionItems())
            }

            return
        case 'v':
            if (mediaStore.clipboard) {
                event.preventDefault()
                closeContextMenu()
                mediaStore.pasteInto(mediaStore.currentPath || '/')
            }

            return
    }
}

onMounted(() => {
    window.addEventListener('keydown', onMediaPageKeydown)
})

onBeforeUnmount(() => {
    window.removeEventListener('keydown', onMediaPageKeydown)
})

// Folders render above files, so shift ranges follow that combined order.
// A folder and a file cannot share a name within one folder, so plain names
// are enough to tell the entries apart.
function orderedEntryNames(): string[] {
    return [
        ...mediaStore.folderTree.folders.map((folder: any) => folder.name),
        ...mediaStore.folderTree.files.map((file: any) => file.name),
    ]
}

function isFolderName(name: string): boolean {
    return mediaStore.folderTree.folders.some((folder: any) => folder.name === name)
}

function selectFiles(element: any, event: MouseEvent, isFolder = false) {
    // Rename/preview/delete/pin buttons manage their own actions.
    if ((event.target as HTMLElement).closest('button')) return

    // Select mode: a plain tap toggles the entry instead of replacing the
    // selection (files) or opening the folder.
    if (selectionMode.value && !(event.ctrlKey || event.metaKey || event.shiftKey)) {
        selectionAnchor = element.name
        mediaStore.selectedFiles = mediaStore.selectedFiles.includes(element.name)
            ? mediaStore.selectedFiles.filter((name) => name !== element.name)
            : [...mediaStore.selectedFiles, element.name]

        return
    }

    const names = orderedEntryNames()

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

        return
    }

    if (isFolder) {
        // A plain click keeps opening the folder instead of selecting it.
        mediaStore.getTree(joinBrowsePath(mediaStore.folderTree.source, element.name))

        return
    }

    mediaStore.selectedFiles = [element.name]
}

// A drag that starts on a selected row carries the whole selection.
function dragSelectionItems(itemData: any) {
    const selected = mediaStore.selectedFiles
        .map((name) => mediaStore.folderTree.files.find((file: any) => file.name === name))
        .filter((file) => file !== undefined)

    return selected.length > 1 && selected.some((file) => file.name === itemData.name) ? selected : [itemData]
}

function selectionItems(): ClipboardItem[] {
    return mediaStore.selectedFiles
        .filter((name) => isFolderName(name) || mediaStore.folderTree.files.some((file: any) => file.name === name))
        .map((name) => ({
            source: joinBrowsePath(mediaStore.folderTree.source, name),
            name,
            isFolder: isFolderName(name),
        }))
}

function selectionPaths(): string[] {
    return selectionItems().map((item) => item.source)
}

function isClipboardItem(name: string) {
    return mediaStore.clipboard?.items.some((item) => item.name === name) ?? false
}

// The right-clicked entry carries the whole file selection when it belongs
// to it, otherwise it acts alone. Folders always act alone.
function contextMenuItems(): ClipboardItem[] {
    const menu = contextMenu.value

    if (!menu.item) {
        return []
    }

    if (!menu.isFolder && mediaStore.selectedFiles.includes(menu.item.name)) {
        return selectionItems()
    }

    const source = menu.isFolder
        ? joinBrowsePath(mediaStore.folderTree.source, menu.item.name)
        : menu.item.source ?? joinBrowsePath(mediaStore.folderTree.source, menu.item.name)

    return [{ source, name: menu.item.name, isFolder: menu.isFolder }]
}

function openContextMenu(event: MouseEvent, item: any, isFolder: boolean) {
    event.preventDefault()
    event.stopPropagation()

    if (!isFolder && !mediaStore.selectedFiles.includes(item.name)) {
        mediaStore.selectedFiles = [item.name]
    }

    const menuWidth = 224
    const x = Math.min(event.clientX, window.innerWidth - menuWidth - 8)
    const y = Math.min(event.clientY, window.innerHeight - 340)

    contextMenu.value = { show: true, x, y, item, isFolder }
}

function openPaneContextMenu(event: MouseEvent) {
    event.preventDefault()
    contextMenu.value = { show: true, x: event.clientX, y: event.clientY, item: null, isFolder: false }
}

function isHighlighted(source: string) {
    return mediaStore.highlightPaths.includes(source.replace(/\\/g, '/'))
}

// Scrolls the first highlighted row into sight after the listing of a
// changed folder arrives.
watch(
    () => mediaStore.folderTree,
    async () => {
        if (!mediaStore.highlightPaths.length) {
            return
        }

        await nextTick()

        document
            .querySelector('[data-media-changed="1"]')
            ?.scrollIntoView({ block: 'center', behavior: 'smooth' })
    },
)

function closeContextMenu() {
    contextMenu.value.show = false
}

interface ContextMenuEntry {
    id: string
    icon: string
    label: string
    disabled?: boolean
}

const contextMenuEntries = computed<ContextMenuEntry[]>(() => {
    const menu = contextMenu.value
    const clipboard = mediaStore.clipboard
    const entries: ContextMenuEntry[] = []

    if (!menu.item) {
        entries.push({ id: 'select-all', icon: 'bi-check-all', label: 'media.selectAll' })
        entries.push({ id: 'new-folder', icon: 'bi-folder-plus', label: 'media.createFolder' })
        entries.push({
            id: 'paste',
            icon: 'bi-clipboard',
            label: 'media.pasteHere',
            disabled: !clipboard,
        })

        return entries
    }

    if (menu.isFolder) {
        entries.push({ id: 'open', icon: 'bi-folder-fill', label: 'media.open' })
        entries.push({
            id: 'paste',
            icon: 'bi-clipboard',
            label: 'media.pasteHere',
            disabled: !clipboard,
        })
    } else {
        entries.push({ id: 'preview', icon: 'bi-play-fill', label: 'media.preview' })
    }

    entries.push({ id: 'cut', icon: 'bi-scissors', label: 'media.cut' })
    entries.push({ id: 'copy', icon: 'bi-copy', label: 'media.copy' })
    entries.push({ id: 'rename', icon: 'bi-pencil-square', label: 'media.rename' })
    entries.push({ id: 'duplicate', icon: 'bi-files', label: 'media.duplicate' })

    if (!menu.isFolder) {
        entries.push({ id: 'download', icon: 'bi-download', label: 'media.download' })
    }

    entries.push({ id: 'delete', icon: 'bi-x-circle-fill', label: 'media.delete' })

    return entries
})

async function runContextAction(id: string) {
    const menu = contextMenu.value

    closeContextMenu()

    switch (id) {
        case 'select-all': {
            const names = orderedEntryNames()

            selectionAnchor = names.at(-1) ?? ''
            mediaStore.selectedFiles = names

            return
        }
        case 'new-folder':
            showCreateModal.value = true

            return
        case 'open':
            mediaStore.getTree(joinBrowsePath(mediaStore.folderTree.source, menu.item.name))

            return
        case 'preview':
            showPreviewModal.value = true
            setPreviewData(menu.item.name)

            return
        case 'cut':
            mediaStore.setClipboard('cut', contextMenuItems())

            return
        case 'copy':
            mediaStore.setClipboard('copy', contextMenuItems())

            return
        case 'paste': {
            const target =
                menu.item && menu.isFolder
                    ? joinBrowsePath(mediaStore.folderTree.source, menu.item.name)
                    : mediaStore.currentPath || '/'

            await mediaStore.pasteInto(target)

            // Pasting into a subfolder opens it, so the new items are in
            // view with their highlight.
            if (menu.item && menu.isFolder && target !== mediaStore.currentPath) {
                mediaStore.getTree(target)
            }

            return
        }
        case 'rename':
            setRenameValues(
                menu.item.source ?? joinBrowsePath(mediaStore.folderTree.source, menu.item.name),
                menu.isFolder,
            )

            return
        case 'duplicate':
            await mediaStore.duplicateItems(contextMenuItems())

            return
        case 'download':
            for (const item of contextMenuItems()) {
                await downloadFile(item.source, item.name)
            }

            return
        case 'delete':
            requestDelete(contextMenuItems().map((item) => item.source))

            return
    }
}

async function downloadFile(path: string, name: string) {
    try {
        const url = await createFilePreviewUrl(configStore.channels[configStore.i]?.id, path)
        const anchor = document.createElement('a')

        anchor.href = url
        anchor.download = name
        document.body.appendChild(anchor)
        anchor.click()
        anchor.remove()
    } catch (error) {
        indexStore.msgAlert('error', `${t('media.downloadError')}: ${error}`, 3)
    }
}

function requestDelete(paths: string[]) {
    if (!paths.length) {
        return
    }

    deleteQueue.value = paths
    showDeleteModal.value = true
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

    // Ctrl or Cmd while dropping copies instead of moving.
    const copyDrop = event.ctrlKey || event.metaKey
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
            await startTransfer(copyDrop ? 'copy' : 'move', move.source, move.target)
        } catch (e) {
            const label = copyDrop ? t('media.copyError') : t('media.moveError')

            indexStore.msgAlert('error', `${label}: ${e}`, 3)
        }
    }

    if (moves.length) {
        mediaStore.markRecentPaths(moves.map((move) => move.target))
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

    if (del && deleteQueue.value.length) {
        for (const source of deleteQueue.value) {
            try {
                await startTransfer('delete', source, undefined, recursive.value)
            } catch (e) {
                indexStore.msgAlert('error', `${t('media.deleteError')}: ${e}`, 5)
            }
        }

        mediaStore.selectedFiles = []
    }

    deleteQueue.value = []
    recursive.value = false
}

const deleteHasFolder = computed(() =>
    deleteQueue.value.some((path) => !extensionsArr.value.some((suffix) => path.endsWith(suffix))),
)

const deleteSummary = computed(() => {
    if (deleteQueue.value.length === 1) {
        return dir_file(deleteQueue.value[0]).file
    }

    return `${deleteQueue.value.length} ${t('media.items')}`
})

const deleteTitle = computed(() => {
    if (deleteQueue.value.length > 1) {
        return `${t('media.delete')} ${deleteSummary.value}`
    }

    const isFile = extensionsArr.value.some((suffix) => deleteQueue.value[0]?.endsWith(suffix))

    return `${t('media.delete')} ${isFile ? t('media.file') : t('media.folder')}`
})

const deleteText = computed(() => {
    const names = deleteQueue.value.map((path) => dir_file(path).file).join(', ')

    return `${t('media.deleteQuestion')}:<br /><strong>${names}</strong>`
})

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
                mediaStore.markRecentPaths([path])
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

        if (uploadCancelled.value) {
            uploadTask.value = t('media.uploadCancelled')
            indexStore.msgAlert('warning', t('media.uploadCancelled'), 3)
        } else {
            uploadTask.value = 'Done...'

            mediaStore.markRecentPaths(
                filesToUpload.map((file) => `${targetPath}/${file.name}`.replace(/\/+/g, '/')),
            )
        }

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

// Live updates: the backend pushes an event after every file change, so the
// open browser view refreshes itself instead of waiting for a manual reload.
let mediaEvents: EventSource | null = null

function closeMediaEvents() {
    mediaEvents?.close()
    mediaEvents = null
}

function openMediaEvents() {
    closeMediaEvents()

    const id = configStore.channels[configStore.i]?.id

    if (!authStore.uuid || !id) {
        return
    }

    mediaEvents = new EventSource(`/data/event/${id}?endpoint=media&uuid=${authStore.uuid}`)
    mediaEvents.addEventListener('media', refreshOnMediaEvent)
}

// Own mutations refresh their listing directly; an event arriving right
// after would only repeat the same fetch. Anything else (other tab, other
// user, external file drop) shows up through this path.
const refreshOnMediaEvent = useDebounceFn(() => {
    if (Date.now() - mediaStore.lastTreeRefresh < 1500) {
        return
    }

    if (mediaStore.searchQuery) {
        mediaStore.searchFiles(mediaStore.searchQuery)
    } else {
        mediaStore.getTree(mediaStore.currentPath)
    }
}, 500)

// Background transfer jobs: refresh the listing when something finished and
// report failures and cancellations.
const processedJobs = new Set<string>()

watch(
    transfers,
    (list) => {
        for (const transfer of list) {
            if (transfer.state === 'running' || processedJobs.has(transfer.id)) {
                continue
            }

            processedJobs.add(transfer.id)

            if (transfer.state === 'done') {
                if (transfer.target) {
                    mediaStore.markRecentPaths([transfer.target])
                }

                refreshOnMediaEvent()
            } else if (transfer.state === 'failed') {
                indexStore.msgAlert('error', `${t('media.transferFailed')}: ${transfer.message}`, 5)
            } else if (transfer.state === 'cancelled') {
                indexStore.msgAlert('warning', t('media.transferCancelled'), 3)
                refreshOnMediaEvent()
            }
        }
    },
    { deep: true },
)

onMounted(() => {
    refreshTransfers()
})

onMounted(async () => {
    if (!authStore.uuid) {
        await authStore.obtainUuid()
    }

    openMediaEvents()
})

onBeforeUnmount(closeMediaEvents)

watch(
    () => configStore.channels[configStore.i]?.id,
    () => {
        if (mediaEvents) {
            openMediaEvents()
        }
    },
)
</script>
<template>
    <div>
        <div class="h-[calc(100vh-140px)] px-2">
            <div class="flex items-center">
                <div class="flex items-center pe-1 ps-2">
                    <button
                        class="btn btn-sm btn-ghost w-8 h-8 min-h-0 p-0"
                        :disabled="!mediaStore.canGoBack"
                        :title="`${t('media.goBack')} (Alt+Left)`"
                        @click="mediaStore.goBack()"
                    >
                        <i class="bi-chevron-left" />
                    </button>
                    <button
                        class="btn btn-sm btn-ghost w-8 h-8 min-h-0 p-0"
                        :disabled="!mediaStore.canGoForward"
                        :title="`${t('media.goForward')} (Alt+Right)`"
                        @click="mediaStore.goForward()"
                    >
                        <i class="bi-chevron-right" />
                    </button>
                </div>
                <nav class="text-sm breadcrumbs px-1 flex-1">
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
                        <div
                            class="relative h-full overflow-y-auto"
                            @drop="onPaneDrop"
                            @dragover.prevent
                            @contextmenu="openPaneContextMenu"
                        >
                            <table v-if="mediaStore.folderTree.parent" class="table table-zebra table-fixed">
                                <tbody>
                                    <tr
                                        v-for="folder in mediaStore.folderTree.folders"
                                        :key="folder.uid"
                                        class="grid grid-cols-[auto_92px] border-b border-base-content/20 select-none cursor-context-menu"
                                        :class="{
                                            'bg-warning/40!': mediaStore.selectedFiles.includes(folder.name),
                                            'media-changed': isHighlighted(
                                                joinBrowsePath(mediaStore.folderTree.source, folder.name),
                                            ),
                                        }"
                                        :data-media-changed="
                                            isHighlighted(joinBrowsePath(mediaStore.folderTree.source, folder.name))
                                                ? '1'
                                                : null
                                        "
                                        @click="selectFiles(folder, $event, true)"
                                        @dblclick="
                                            selectionMode &&
                                                mediaStore.getTree(
                                                    joinBrowsePath(mediaStore.folderTree.source, folder.name),
                                                )
                                        "
                                        @drop="handleDrop($event, folder, false)"
                                        @dragover="handleDragOver"
                                        @dragleave="handleDragLeave"
                                        @contextmenu="openContextMenu($event, folder, true)"
                                    >
                                        <td class="px-2 py-1.5 truncate cursor-pointer">
                                            <a class="truncate">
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
                                                    requestDelete([
                                                        joinBrowsePath(mediaStore.folderTree.source, folder.name),
                                                    ])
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
                                        :class="{
                                            'bg-warning/40!': mediaStore.selectedFiles.includes(element.name),
                                            'opacity-45!':
                                                mediaStore.clipboard?.mode === 'cut' && isClipboardItem(element.name),
                                            'media-changed': isHighlighted(
                                                joinBrowsePath(mediaStore.folderTree.source, element.name),
                                            ),
                                        }"
                                        :data-media-changed="
                                            isHighlighted(joinBrowsePath(mediaStore.folderTree.source, element.name))
                                                ? '1'
                                                : null
                                        "
                                        @dragstart="handleDragStart($event, element)"
                                        @click="selectFiles(element, $event)"
                                        @contextmenu="openContextMenu($event, element, false)"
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
                                                    requestDelete([
                                                        joinBrowsePath(mediaStore.folderTree.source, element.name),
                                                    ])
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
                        class="btn btn-sm btn-ghost join-item"
                        :disabled="!mediaStore.selectedFiles.length"
                        :title="t('media.cut')"
                        @click="mediaStore.setClipboard('cut', selectionItems())"
                    >
                        <i class="bi-scissors" />
                    </button>
                    <button
                        class="btn btn-sm btn-ghost join-item"
                        :disabled="!mediaStore.selectedFiles.length"
                        :title="t('media.copy')"
                        @click="mediaStore.setClipboard('copy', selectionItems())"
                    >
                        <i class="bi-copy" />
                    </button>
                    <button
                        class="btn btn-sm btn-ghost join-item"
                        :disabled="!mediaStore.clipboard"
                        :title="t('media.paste')"
                        @click="mediaStore.pasteInto(mediaStore.currentPath || '/')"
                    >
                        <i class="bi-clipboard" :class="{ 'bi-clipboard-check': mediaStore.clipboard?.mode === 'cut' }" />
                    </button>
                    <button
                        class="btn btn-sm btn-ghost join-item"
                        :disabled="!mediaStore.selectedFiles.length"
                        :title="t('media.duplicate')"
                        @click="mediaStore.duplicateItems(selectionItems())"
                    >
                        <i class="bi-files" />
                    </button>
                    <button
                        class="btn btn-sm btn-ghost join-item"
                        :disabled="mediaStore.selectedFiles.length !== 1"
                        :title="t('media.rename')"
                        @click="
                            setRenameValues(
                                joinBrowsePath(mediaStore.folderTree.source, mediaStore.selectedFiles[0]),
                                isFolderName(mediaStore.selectedFiles[0]),
                            )
                        "
                    >
                        <i class="bi-pencil-square" />
                    </button>
                    <button
                        class="btn btn-sm btn-ghost join-item"
                        :disabled="!mediaStore.selectedFiles.length"
                        :title="t('media.delete')"
                        @click="requestDelete(selectionPaths())"
                    >
                        <i class="bi-x-circle-fill" />
                    </button>
                    <button
                        class="btn btn-sm btn-ghost join-item"
                        :class="{ 'text-primary!': selectionMode }"
                        :title="t('media.selectMode')"
                        :aria-pressed="selectionMode"
                        @click="selectionMode = !selectionMode"
                    >
                        <i class="bi-check2-square" />
                    </button>
                    <button
                        class="btn btn-sm btn-ghost join-item"
                        :class="{ 'text-primary!': mediaStore.showAllFiles }"
                        :title="t('media.allFiles')"
                        @click="mediaStore.toggleShowAllFiles()"
                    >
                        <i class="bi" :class="mediaStore.showAllFiles ? 'bi-eye-fill' : 'bi-eye-slash'" />
                    </button>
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

        <GenericModal :show="showDeleteModal" :title="deleteTitle" :text="deleteText" :modal-action="deleteFileOrFolder">
            <div>
                <input class="input input-sm w-full text-base-content/80!" type="text" :value="deleteSummary" disabled />
                <div v-if="deleteHasFolder" class="form-control mt-3">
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

                <button v-if="uploading" class="btn btn-sm btn-error w-full mt-2" @click="cancelUpload()">
                    <i class="bi-x-lg" />
                    {{ t('media.transferCancel') }}
                </button>
            </div>
        </GenericModal>
        <TransferPanel />

        <div v-if="contextMenu.show">
            <div
                class="fixed inset-0 z-40 cursor-default"
                @click="closeContextMenu"
                @contextmenu.prevent="closeContextMenu"
            />
            <div
                class="fixed z-50 w-56 rounded-box bg-base-100 p-1 shadow-xl border border-base-content/20"
                :style="{ top: `${contextMenu.y}px`, left: `${contextMenu.x}px` }"
            >
                <ul class="menu menu-sm p-0">
                    <li v-for="entry in contextMenuEntries" :key="entry.id">
                        <button :disabled="entry.disabled" class="rounded-sm" @click="runContextAction(entry.id)">
                            <i class="bi" :class="entry.icon" />
                            {{ t(entry.label) }}
                        </button>
                    </li>
                </ul>
            </div>
        </div>
    </div>
</template>
<style scoped>
/* Rows flash green for a few seconds after a paste, upload, move, copy or
   duplicate, so new items are easy to spot. */
.media-changed {
    animation: media-flash 2.5s ease-out 1;
}

@keyframes media-flash {
    0% {
        background-color: rgb(74 222 128 / 0.4);
    }

    100% {
        background-color: transparent;
    }
}
</style>
