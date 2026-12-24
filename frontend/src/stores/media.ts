import { defineStore } from 'pinia'

import { AuthFetchError, authFetch } from '@/composables/authFetch'
import { useTransfers } from '@/composables/useTransfers'
import { i18n } from '@/i18n'
import { useAuth } from './auth'
import { useConfig } from './config'
import { useIndex } from './index'

import { playlistOperations } from '../composables/helper'

const { genUID } = playlistOperations()

// Guard against out-of-order responses when the query changes quickly.
let searchSequence = 0

// Guard against stale duration batches after a folder switch.
let durationSequence = 0

// Pending highlight timeout; kept outside the reactive state.
let highlightTimer: ReturnType<typeof setTimeout> | null = null

// Filesystem-like clipboard entry: a mode plus the sources to paste.
export interface ClipboardItem {
    source: string
    name: string
    isFolder: boolean
}

// Build a name that does not collide with `existing`: appends " (n)" before
// the extension, starting at 1.
export function uniqueName(name: string, existing: string[]): string {
    if (!existing.includes(name)) {
        return name
    }

    const dot = name.lastIndexOf('.')
    const base = dot > 0 ? name.slice(0, dot) : name
    const ext = dot > 0 ? name.slice(dot) : ''
    let counter = 1
    let candidate = `${base} (${counter})${ext}`

    while (existing.includes(candidate)) {
        counter += 1
        candidate = `${base} (${counter})${ext}`
    }

    return candidate
}

// Sources of extra roots are absolute paths (a Windows drive or any absolute
// path on Unix), while storage-rooted sources never start with a separator.
export function isExtraRootSource(source: string) {
    return /^[A-Za-z]:[\\/]/.test(source) || source.startsWith('/')
}

export function joinBrowsePath(parent: string, name: string) {
    if (isExtraRootSource(parent)) {
        return `${parent}/${name}`.replace(/\\/g, '/').replace(/\/[/]+/g, '/')
    }

    return `/${parent}/${name}`.replace(/\/[/]+/g, '/')
}

// Source of a listed file for API calls that expect a path: relative
// listings of the storage root use the bare name, everything else joins the
// browsed folder in front.
export function browseFileSource(folder: string, name: string) {
    return folder ? joinBrowsePath(folder, name) : name
}

// Parent of an absolute or storage-relative browse path, without a trailing
// separator.
export function parentBrowsePath(path: string) {
    const normalized = path.replace(/\\/g, '/').replace(/\/+$/, '')
    const segments = normalized.split('/')

    return segments.slice(0, -1).join('/') || '/'
}

export const useMedia = defineStore('media', {
    state: () => ({
        currentPath: '',
        crumbs: [] as Crumb[],
        selectedFiles: [] as string[],
        // Active while a search query is set: folders and files are browse
        // sources from anywhere below the searched folder, files carry the
        // full path in `source` for playlist drops.
        searchQuery: '',
        searchResults: null as null | {
            folders: { uid: string; name: string; source: string }[]
            files: any[]
        },
        folderTree: {
            source: '',
            parent: '',
            parent_folders: [],
            folders: [],
            files: [],
        } as FileFolderObject,
        folderList: {
            source: '',
            parent: '',
            folders: [],
        } as FolderObject,
        folderCrumbs: [] as Crumb[],
        preferredFolders: [] as string[],
        drives: [] as string[],
        isLoading: false,
        // Cut/copy clipboard, shared by the context menu, toolbar and
        // keyboard shortcuts of the media browser.
        clipboard: null as null | { mode: 'copy' | 'cut'; items: ClipboardItem[] },
        // Show every file, not only the ones with a configured media
        // extension.
        showAllFiles: localStorage.getItem('ffplayout_media_all_files') === '1',
        // Time of the last full folder listing. External changes arriving
        // shortly after an own mutation are already covered by its refresh.
        lastTreeRefresh: 0,
        // Navigation history of browsed folders, for the back/forward
        // buttons.
        history: [] as string[],
        historyIndex: -1,
        // Sources of items created or moved by recent operations; the view
        // highlights them until the timer clears the list.
        highlightPaths: [] as string[],
    }),

    getters: {
        isPreferred: (state) => {
            return (path: string) => state.preferredFolders.includes(path)
        },
        canGoBack: (state) => {
            return state.historyIndex > 0
        },
        canGoForward: (state) => {
            return state.historyIndex < state.history.length - 1
        },
    },
    actions: {
        async loadDrives() {
            const authStore = useAuth()
            const configStore = useConfig()
            const id = configStore.channels[configStore.i]?.id

            try {
                const roots = await authFetch<string[]>(`/api/file/${id}/drives`, {
                    headers: { ...authStore.authHeader },
                })

                this.drives = Array.isArray(roots) ? roots : []
            } catch {
                this.drives = []
            }

            return this.drives
        },

        // The browser starts on the first starred folder, or the first drive
        // when nothing is pinned.
        async initialBrowsePath(): Promise<string> {
            const [drives] = await Promise.all([this.loadDrives(), this.loadPreferredFolders()])

            return this.preferredFolders[0] ?? drives[0] ?? ''
        },

        loadPreferredFolders() {
            const authStore = useAuth()
            const configStore = useConfig()
            const id = configStore.channels[configStore.i]?.id

            authFetch<string[]>(`/api/file/${id}/favorites`, {
                headers: { ...authStore.authHeader },
            })
                .then((paths) => {
                    this.preferredFolders = Array.isArray(paths) ? paths : []
                })
                .catch(() => {
                    // Older backend without favorites support: fall back to
                    // browser storage.
                    try {
                        const raw = localStorage.getItem(`ffplayout_preferred_folders_${id}`)

                        this.preferredFolders = raw ? JSON.parse(raw) : []
                    } catch {
                        this.preferredFolders = []
                    }
                })
        },

        savePreferredFolders() {
            const configStore = useConfig()
            const id = configStore.channels[configStore.i]?.id

            localStorage.setItem(`ffplayout_preferred_folders_${id}`, JSON.stringify(this.preferredFolders))
        },

        async togglePreferredFolder(path: string) {
            const authStore = useAuth()
            const configStore = useConfig()
            const id = configStore.channels[configStore.i]?.id
            const wasPinned = this.preferredFolders.includes(path)

            if (wasPinned) {
                this.preferredFolders = this.preferredFolders.filter((p) => p !== path)
            } else {
                this.preferredFolders.push(path)
            }

            const request = wasPinned ? { method: 'DELETE' as const } : { method: 'POST' as const }

            await authFetch<void>(`/api/file/${id}/favorites`, {
                ...request,
                headers: { ...configStore.contentType, ...authStore.authHeader },
                body: JSON.stringify({ path }),
            }).catch(() => {
                // Keep pins working against older backends by persisting
                // them in browser storage.
                this.savePreferredFolders()
            })
        },

        // Remember a browsed folder for the back/forward navigation.
        recordHistory(path: string) {
            if (this.history[this.historyIndex] === path) {
                return
            }

            this.history = [...this.history.slice(0, this.historyIndex + 1), path]
            this.historyIndex = this.history.length - 1
        },

        async goBack() {
            if (!this.canGoBack) {
                return
            }

            this.historyIndex -= 1

            await this.getTree(this.history[this.historyIndex])
        },

        async goForward() {
            if (!this.canGoForward) {
                return
            }

            this.historyIndex += 1

            await this.getTree(this.history[this.historyIndex])
        },

        // Flag sources of just-created or just-moved items, so the view can
        // flash them and scroll them into sight.
        markRecentPaths(paths: string[]) {
            const normalized = paths
                .map((path) => path.replace(/\\/g, '/').replace(/\/+/g, '/'))
                .filter(Boolean)

            if (!normalized.length) {
                return
            }

            this.highlightPaths = [...new Set([...this.highlightPaths, ...normalized])]

            if (highlightTimer) {
                clearTimeout(highlightTimer)
            }

            highlightTimer = setTimeout(() => {
                this.highlightPaths = []
                highlightTimer = null
            }, 4000)
        },

        async moveItem(source: string, targetFolder: string, name: string) {
            const target = joinBrowsePath(targetFolder, name)
            const indexStore = useIndex()

            if (source === target) {
                return
            }

            try {
                await useTransfers().startTransfer('move', source, target)
                this.markRecentPaths([target])
            } catch (e) {
                indexStore.msgAlert('error', `${i18n.t('media.moveError')}: ${e}`, 3)
            }
        },

        async copyItem(source: string, targetFolder: string, name: string) {
            const target = joinBrowsePath(targetFolder, name)
            const indexStore = useIndex()

            try {
                await useTransfers().startTransfer('copy', source, target)
                this.markRecentPaths([target])
            } catch (e) {
                indexStore.msgAlert('error', `${i18n.t('media.copyError')}: ${e}`, 3)
            }
        },

        // Run a file browser mutation (`rename`, `copy`, ...) for the
        // current channel, without refreshing the listing.
        async fsCall(operation: string, body: Record<string, unknown>) {
            const authStore = useAuth()
            const configStore = useConfig()
            const id = configStore.channels[configStore.i]?.id

            return authFetch<void>(`/api/file/${id}/${operation}`, {
                method: 'POST',
                headers: { ...configStore.contentType, ...authStore.authHeader },
                body: JSON.stringify(body),
            })
        },

        // Run a single mutation and refresh the browsed folder afterwards,
        // so the result is always visible immediately.
        async fsRequest(operation: string, body: Record<string, unknown>) {
            const result = await this.fsCall(operation, body)

            this.getTree(this.currentPath)

            return result
        },

        // Put files/folders on the internal clipboard (cut or copy mode).
        setClipboard(mode: 'copy' | 'cut', items: ClipboardItem[]) {
            this.clipboard = items.length ? { mode, items: [...items] } : null
        },

        clearClipboard() {
            this.clipboard = null
        },

        toggleShowAllFiles() {
            this.showAllFiles = !this.showAllFiles
            localStorage.setItem('ffplayout_media_all_files', this.showAllFiles ? '1' : '0')

            if (this.searchQuery) {
                this.searchFiles(this.searchQuery)
            } else {
                this.getTree(this.currentPath)
            }
        },

        // Paste the clipboard into `targetFolder`. Pasting into the browsed
        // folder resolves name conflicts by appending " (n)". Cut items are
        // removed from the clipboard afterwards, copies stay for re-use.
        async pasteInto(targetFolder: string) {
            const indexStore = useIndex()
            const clipboard = this.clipboard

            if (!clipboard?.items.length) {
                return
            }

            const destination = targetFolder.replace(/\\/g, '/').replace(/\/+$/, '') || '/'
            const knownNames =
                destination === (this.currentPath || '/')
                    ? [...this.folderTree.folders.map((folder: Folder) => folder.name), ...this.folderTree.files.map((file: FileObject) => file.name)]
                    : []
            const usedNames = [...knownNames]

            let moved = 0
            const movedTargets: string[] = []
            const { startTransfer } = useTransfers()

            for (const item of clipboard.items) {
                const name = uniqueName(item.name, usedNames)
                usedNames.push(name)
                const target = joinBrowsePath(destination, name)

                if (clipboard.mode === 'cut' && item.source === target) {
                    continue
                }

                const kind = clipboard.mode === 'cut' ? 'move' : 'copy'

                try {
                    await startTransfer(kind, item.source, target)
                    moved += 1
                    movedTargets.push(target)
                } catch (e) {
                    indexStore.msgAlert('error', `${i18n.t('media.pasteError')}: ${e}`, 3)
                }
            }

            if (moved) {
                indexStore.msgAlert(
                    'success',
                    i18n.t(clipboard.mode === 'cut' ? 'media.movedItems' : 'media.copiedItems', { n: moved }),
                    2,
                )

                this.markRecentPaths(movedTargets)
            }

            if (clipboard.mode === 'cut') {
                this.clipboard = null
            }
        },

        // Duplicate files/folders inside the folder that contains them.
        async duplicateItems(items: ClipboardItem[]) {
            const indexStore = useIndex()
            const names = [...this.folderTree.folders.map((folder: Folder) => folder.name), ...this.folderTree.files.map((file: FileObject) => file.name)]
            let copies = 0
            const copiedTargets: string[] = []
            const { startTransfer } = useTransfers()

            for (const item of items) {
                const parent = parentBrowsePath(item.source)
                const target = joinBrowsePath(parent, uniqueName(item.name, names))
                names.push(target.split('/').filter(Boolean).slice(-1)[0] ?? item.name)

                try {
                    await startTransfer('copy', item.source, target)
                    copies += 1
                    copiedTargets.push(target)
                } catch (e) {
                    indexStore.msgAlert('error', `${i18n.t('media.duplicateError')}: ${e}`, 3)
                }
            }

            if (copies) {
                indexStore.msgAlert('success', i18n.t('media.duplicatedItems', { n: copies }), 2)

                this.markRecentPaths(copiedTargets)
            }
        },

        async getTree(path: string, foldersOnly: boolean = false) {
            if (!foldersOnly) {
                this.isLoading = true
                this.lastTreeRefresh = Date.now()
                this.loadPreferredFolders()

                // Leaving the folder invalidates the change highlights.
                if (path !== this.currentPath) {
                    this.highlightPaths = []
                }
            }

            const authStore = useAuth()
            const configStore = useConfig()
            const indexStore = useIndex()
            const id = configStore.channels[configStore.i]?.id
            const crumbs: Crumb[] = []
            let root = '/'

            await authFetch<any>(`/api/file/${id}/browse`, {
                method: 'POST',
                headers: { ...configStore.contentType, ...authStore.authHeader },
                // Fast listing without ffprobe: durations arrive afterwards
                // through the batch endpoint, so large folders open
                // instantly.
                body: JSON.stringify({
                    source: path,
                    folders_only: foldersOnly,
                    with_duration: false,
                    all_files: this.showAllFiles,
                }),
            })
                .then((data) => {
                    if (isExtraRootSource(data.source)) {
                        // Breadcrumbs of an absolute extra-root path are the
                        // path segments themselves.
                        root = ''

                        for (const segment of data.source.split('/').filter(Boolean)) {
                            root += `${segment}/`
                            crumbs.push({ text: segment, path: root })
                        }
                    } else {
                        const pathStr = `${data.parent}/` + data.source
                        const pathArr = pathStr.split('/')

                        if (path && path !== '/') {
                            for (const crumb of pathArr) {
                                if (crumb === data.parent) {
                                    crumbs.push({ text: crumb, path: root })
                                } else if (crumb) {
                                    root += crumb + '/'
                                    crumbs.push({ text: crumb, path: root })
                                }
                            }
                        } else {
                            crumbs.push({ text: data.parent, path: '' })
                        }
                    }

                    if (foldersOnly) {
                        this.folderCrumbs = crumbs
                        data.parent_folders = data.parent_folders?.map((i: any) => ({ uid: genUID(), name: i })) ?? []
                        data.folders = Array.isArray(data.folders)
                            ? data.folders.map((i: any) => ({ uid: genUID(), name: i }))
                            : []
                        data.files = Array.isArray(data.files)
                            ? data.files.map((i: any) => ({ ...i, uid: genUID() }))
                            : []
                        this.folderList = data
                    } else {
                        this.currentPath = path
                        this.recordHistory(path)
                        this.crumbs = crumbs
                        // Navigating leaves the search results mode.
                        this.searchQuery = ''
                        this.searchResults = null
                        // A new folder listing invalidates any selection.
                        this.selectedFiles = []
                        data.parent_folders = data.parent_folders?.map((i: any) => ({ uid: genUID(), name: i })) ?? []
                        data.folders = Array.isArray(data.folders)
                            ? data.folders.map((i: any) => ({ uid: genUID(), name: i }))
                            : []
                        // Stable list keys, also for listings without probe.
                        data.files = Array.isArray(data.files)
                            ? data.files.map((i: any) => ({ ...i, uid: genUID() }))
                            : []
                        this.folderTree = data
                    }
                })
                .catch((error) => {
                    const message =
                        error instanceof AuthFetchError && error.message ? error.message : i18n.t('media.notExists')

                    indexStore.msgAlert('error', message, 3)
                })

            this.isLoading = false

            if (!foldersOnly) {
                void this.fetchDurations()
            }
        },

        // Fill the missing durations of the current listing with one
        // background request, so large folders open instantly. A folder
        // switch while probing invalidates the result.
        async fetchDurations() {
            const sequence = ++durationSequence
            const authStore = useAuth()
            const configStore = useConfig()
            const id = configStore.channels[configStore.i]?.id

            const path = this.currentPath
            const sources = this.folderTree.files.map((file: any) =>
                browseFileSource(this.folderTree.source, file.name),
            )

            if (!sources.length) return

            try {
                const durations = await authFetch<number[]>(`/api/file/${id}/media-info-batch`, {
                    method: 'POST',
                    headers: { ...configStore.contentType, ...authStore.authHeader },
                    body: JSON.stringify({ sources }),
                })

                if (sequence !== durationSequence || path !== this.currentPath) return

                for (const [index, file] of this.folderTree.files.entries()) {
                    if (!file.duration) {
                        file.duration = durations[index] ?? 0
                    }
                }
            } catch {
                // Durations stay at the listing default; drops re-probe on
                // demand.
            }
        },

        // Backend-driven recursive name search below the current folder.
        // An empty query leaves the results mode and shows the folder again.
        async searchFiles(query: string) {
            const term = query.trim()
            this.searchQuery = term

            // Invalidate any in-flight request first, so clearing the query
            // cannot be overwritten by a late response.
            const sequence = ++searchSequence

            if (!term) {
                this.searchResults = null

                return
            }

            const authStore = useAuth()
            const configStore = useConfig()
            const indexStore = useIndex()
            const id = configStore.channels[configStore.i]?.id

            this.isLoading = true

            await authFetch<any>(`/api/file/${id}/browse`, {
                method: 'POST',
                headers: { ...configStore.contentType, ...authStore.authHeader },
                body: JSON.stringify({
                    source: this.currentPath || '/',
                    search: term,
                    folders_only: false,
                    all_files: this.showAllFiles,
                }),
            })
                .then((data) => {
                    if (sequence !== searchSequence) return

                    // The backend reports full browse sources in `name`;
                    // display the base name and keep the path in `source`.
                    const folders = (Array.isArray(data.folders) ? data.folders : []).map((source: string) => ({
                        uid: genUID(),
                        name: source.split('/').filter(Boolean).slice(-1)[0] ?? source,
                        source,
                    }))
                    const files = (Array.isArray(data.files) ? data.files : []).map((file: any) => ({
                        uid: genUID(),
                        name: String(file.name).split('/').filter(Boolean).slice(-1)[0] ?? file.name,
                        source: file.name,
                        duration: file.duration ?? 0,
                    }))

                    this.selectedFiles = []
                    this.searchResults = { folders, files }
                })
                .catch((error) => {
                    if (sequence !== searchSequence) return

                    const message =
                        error instanceof AuthFetchError && error.message ? error.message : i18n.t('media.notExists')

                    indexStore.msgAlert('error', message, 3)
                })

            this.isLoading = false
        },
    },
})
