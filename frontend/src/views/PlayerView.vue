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

import { VueDatePicker } from '@vuepic/vue-datepicker'
import { de, enUS, ptBR, ru } from 'date-fns/locale'
import '@vuepic/vue-datepicker/dist/main.css'

// @ts-ignore
import { Splitpanes, Pane } from 'splitpanes'

import { computed, ref, onBeforeMount, onBeforeUnmount, watch } from 'vue'
import { cloneDeep } from 'es-toolkit/object'
import { useI18n } from 'vue-i18n'
import { useWindowSize } from '@vueuse/core'
import { storeToRefs } from 'pinia'
import { useHead } from '@unhead/vue'

dayjs.extend(customParseFormat)
dayjs.extend(LocalizedFormat)
dayjs.extend(timezone)
dayjs.extend(utc)

import PlayerControl from '@/components/player/PlayerControl.vue'
import MediaBrowser from '@/components/MediaBrowser.vue'
import PlaylistTable from '@/components/player/PlaylistTable.vue'
import RundownTable from '@/components/player/RundownTable.vue'
import TrimPreview from '@/components/player/TrimPreview.vue'
import PlaylistGraphicsEditor from '@/components/graphics/PlaylistGraphicsEditor.vue'
import GenericModal from '@/components/utils/GenericModal.vue'
import FileBrowserModal from '@/components/utils/FileBrowserModal.vue'
import PlaylistGenerator from '@/components/player/PlaylistGenerator.vue'
import VideoPlayer from '@/components/utils/VideoPlayer.vue'
import TimePicker from '@/components/utils/TimePicker.vue'
import SvgIcon from '@/components/utils/SvgIcon.vue'

import { authFetch } from '@/composables/authFetch'
import { browseChannelPaths } from '@/composables/fileBrowser'
import { stringFormatter, playlistOperations } from '@/composables/helper'
import { createFilePreviewUrl, storagePreviewPath } from '@/composables/fileAccess'
import { confirmDialog } from '@/composables/confirm'
import { rundownColorClass, rundownColors } from '@/composables/rundownFilter'
import { useAuth } from '@/stores/auth'
import { useIndex } from '@/stores/index'
import { useConfig } from '@/stores/config'
import { useMedia } from '@/stores/media'
import { usePlaylist } from '@/stores/playlist'
import { useRundown } from '@/stores/rundown'

const { locale, t } = useI18n()
const { width } = useWindowSize({ initialWidth: 800 })
const { mediaType, filename } = stringFormatter()
const { processPlaylist, genUID } = playlistOperations()

const authStore = useAuth()
const configStore = useConfig()
const indexStore = useIndex()
const mediaStore = useMedia()
const playlistStore = usePlaylist()
const rundownStore = useRundown()

const { listDate, firstLoad } = storeToRefs(usePlaylist())

const beforeDayStart = ref(false)
const targetDate = ref(dayjs().tz(configStore.timezone).format('YYYY-MM-DD'))
const playlistTable = ref()
const editId = ref(-1)
const rundownEditId = ref(-1)
const textFile = ref()
const lang = ref()

const showPreviewModal = ref(false)
const showSourceModal = ref(false)
const showImportModal = ref(false)
const showCopyModal = ref(false)
const showDeleteModal = ref(false)
const showPlaylistGenerator = ref(false)

const previewName = ref('')
const previewUrl = ref('')
const previewSource = ref<{ src: string; type: string }>()
const isVideo = ref(false)
const splitCount = ref(0)
const splitTimes = ref<SplitTime[]>([])

const newSource = ref({
    begin: 0,
    title: null,
    in: 0,
    out: 0,
    duration: 0,
    ad: false,
    source: '',
    audio: '',
    uid: '',
} as PlaylistItem)

const sourceBrowserField = ref<'source' | 'audio'>()
const inspectingSource = ref(false)
const graphicsValid = ref(true)
const trimValid = ref(true)
const hasGraphics = computed(
    () =>
        newSource.value.graphics != null &&
        (!Array.isArray(newSource.value.graphics) || newSource.value.graphics.length > 0),
)
let sourceInspection: AbortController | undefined
const sourceBrowserPath = computed(() =>
    sourceBrowserField.value ? (newSource.value[sourceBrowserField.value] ?? '') : '',
)

function loadSourcePaths(path: string, initial: boolean, signal: AbortSignal) {
    const channel = configStore.channels[configStore.i]?.id
    if (!channel) throw new Error(t('error.notFound'))
    // Remote sources remain editable as URLs; local browsing starts at storage.
    const source = initial && /^[a-z][a-z0-9+.-]*:\/\//i.test(path) ? '' : path
    return browseChannelPaths(channel, source, initial, signal)
}

async function selectSourcePath(path: string) {
    const field = sourceBrowserField.value
    if (!field) return
    if (field === 'audio') {
        newSource.value.audio = path
        return
    }
    sourceInspection?.abort()
    const controller = new AbortController()
    sourceInspection = controller
    inspectingSource.value = true
    try {
        if (configStore.playout.processing.mode === 'rundown') {
            // Validate trims against the probed media and adopt the clamped values.
            const trim = await rundownStore.probeSource({
                source: path,
                seek: newSource.value.in > 0 ? newSource.value.in : 0,
                out: newSource.value.out > 0 ? newSource.value.out : undefined,
            })
            if (controller.signal.aborted) return
            newSource.value.source = path
            newSource.value.in = trim.seek
            newSource.value.out = trim.out
            newSource.value.duration = trim.duration
        } else {
            const channel = configStore.channels[configStore.i]?.id
            const info = await authFetch<{ duration: number }>(`/api/file/${channel}/media-info`, {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ source: path }),
                signal: controller.signal,
            })
            if (controller.signal.aborted) return
            newSource.value.source = path
            newSource.value.duration = info.duration
            newSource.value.out = info.duration
            newSource.value.in = 0
        }
        splitCount.value = 0
        splitTimes.value = []
    } catch (reason) {
        if (!controller.signal.aborted)
            indexStore.msgAlert('error', reason instanceof Error ? reason.message : String(reason), 4)
    } finally {
        if (sourceInspection === controller) inspectingSource.value = false
    }
}

function cancelSourceInspection() {
    sourceInspection?.abort()
    inspectingSource.value = false
}
onBeforeUnmount(cancelSourceInspection)

watch(
    () => [configStore.channels[configStore.i]?.id, showSourceModal.value],
    () => {
        sourceBrowserField.value = undefined
        cancelSourceInspection()
    },
)

watch(
    () => configStore.channels[configStore.i]?.id,
    () => {
        if (showSourceModal.value) processSource(false)
    },
)

switch (locale.value) {
    case 'de':
        lang.value = de
        break
    case 'pt-br':
        lang.value = ptBR
        break
    case 'ru':
        lang.value = ru
        break
    default:
        lang.value = enUS
}

useHead({
    title: computed(() => t('button.player')),
    bodyAttrs: {
        class: computed(() => {
            if (showPlaylistGenerator.value) return 'overflow-hidden'

            return ''
        }),
    },
})

onBeforeMount(() => {
    const currentTime = dayjs().tz(configStore.timezone)

    if (
        firstLoad.value &&
        currentTime.format('YYYY-MM-DD') === playlistStore.listDate &&
        currentTime.format('HH:mm:ss') > '00:00:00' &&
        currentTime.format('HH:mm:ss') < configStore.playout.playlist.day_start
    ) {
        listDate.value = dayjs(playlistStore.listDate).subtract(1, 'day').format('YYYY-MM-DD')
        beforeDayStart.value = true
    }
})

function closeGenerator() {
    showPlaylistGenerator.value = false
}

// The media drawer next to the playlist is a user choice and survives
// reloads.
const showMediaDrawer = ref(localStorage.getItem('ffplayout_media_drawer') !== '0')

function toggleMediaDrawer() {
    showMediaDrawer.value = !showMediaDrawer.value
    localStorage.setItem('ffplayout_media_drawer', showMediaDrawer.value ? '1' : '0')
}

function closePlayer() {
    showPreviewModal.value = false
    isVideo.value = false
}

function previewBrowserFile(name: string) {
    return setPreviewData(storagePreviewPath(name, mediaStore.folderTree.source))
}

async function setPreviewData(path: string) {
    const fullPath = storagePreviewPath(path)

    previewName.value = fullPath.split('/').slice(-1)[0] ?? ''
    showPreviewModal.value = true

    if (path.match(/^http/)) {
        previewUrl.value = path
    } else {
        try {
            previewUrl.value = await createFilePreviewUrl(configStore.channels[configStore.i]?.id, fullPath)
        } catch (error) {
            indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 5)
            return
        }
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

function splitClip() {
    splitTimes.value = []
    for (let i = 0; i < splitCount.value; i++) {
        splitTimes.value.push({ id: i, val: (newSource.value.out / (splitCount.value + 1)) * (i + 1) })
    }
}

function splitSource(pos: number) {
    for (let i = 0; i < splitTimes.value.length; i++) {
        const source = cloneDeep(newSource.value)
        source.out = splitTimes.value[i]?.val ?? 0

        if (i > 0) {
            source.in = splitTimes.value[i - 1]?.val ?? 0
        }

        if (pos === -1) {
            playlistStore.playlist.push(source)
        } else if (i === 0) {
            playlistStore.playlist[pos] = source
        } else {
            playlistStore.playlist.splice(pos + i, 0, source)
        }
    }

    const source = cloneDeep(newSource.value)
    source.in = splitTimes.value[splitCount.value - 1]?.val ?? 0

    if (pos === -1) {
        playlistStore.playlist.push(source)
    } else {
        playlistStore.playlist.splice(pos + splitCount.value, 0, source)
    }
}

function processSource(process: boolean) {
    if (process && inspectingSource.value) return
    if (process && (!graphicsValid.value || !trimValid.value || (splitCount.value > 0 && hasGraphics.value))) {
        indexStore.msgAlert(
            'error',
            t(!graphicsValid.value || !trimValid.value ? 'graphicsEditor.fixErrors' : 'graphicsEditor.splitHelp'),
            4,
        )
        return
    }
    cancelSourceInspection()
    showSourceModal.value = false

    if (process && configStore.playout.processing.mode === 'rundown') {
        const payload = {
            source: newSource.value.source,
            seek: newSource.value.in,
            out: newSource.value.out,
            title: newSource.value.title || undefined,
            ad: Boolean(newSource.value.ad),
            audio: newSource.value.audio,
            // Empty strings clear these fields on edit; undefined keeps them.
            custom_filter: newSource.value.custom_filter ?? undefined,
            note: newSource.value.note ?? undefined,
            color: newSource.value.color ?? undefined,
        }

        const request =
            rundownEditId.value === -1
                ? rundownStore.addItem({ ...payload, after_position: null })
                : rundownStore.editItem(rundownEditId.value, payload)

        request
            .then(() => {
                indexStore.msgAlert('success', t('player.rundownUpdated'), 2)
            })
            .catch((error: any) => {
                indexStore.msgAlert('error', error?.data ?? (error instanceof Error ? error.message : String(error)), 4)
                rundownStore.fetchQueue()
            })
    } else if (process) {
        if (splitCount.value > 0) {
            splitSource(editId.value)
        } else if (editId.value === -1) {
            playlistStore.playlist.push(newSource.value)
        } else {
            playlistStore.playlist[editId.value] = newSource.value
        }

        processPlaylist(listDate.value, playlistStore.playlist, false)
    }

    editId.value = -1
    rundownEditId.value = -1
    graphicsValid.value = true
    trimValid.value = true
    newSource.value = {
        begin: 0,
        title: '',
        in: 0,
        out: 0,
        duration: 0,
        ad: false,
        source: '',
        audio: '',
        uid: genUID(),
    }

    splitCount.value = 0
    splitTimes.value = []
}

function editPlaylistItem(i: number) {
    const item = playlistStore.playlist[i]
    if (!item) return
    editId.value = i
    // Keep optional/future fields and isolate dialog edits until confirmation.
    newSource.value = cloneDeep(item)
    graphicsValid.value = true
    trimValid.value = true
    showSourceModal.value = true
}

function editRundownItem(id: number) {
    const item = rundownStore.items.find((entry) => entry.id === id)
    if (!item) return
    rundownEditId.value = id
    newSource.value = cloneDeep({ ...item, uid: String(item.id), begin: 0 }) as PlaylistItem
    graphicsValid.value = true
    trimValid.value = true
    showSourceModal.value = true
}

function loopClips() {
    const tempList = []
    let length = 0

    while (length < configStore.playlistLength && playlistStore.playlist.length > 0) {
        for (const item of playlistStore.playlist) {
            if (length < configStore.playlistLength) {
                item.uid = genUID()
                tempList.push(cloneDeep(item))
                length += item.out - item.in
            } else {
                break
            }
        }
    }

    playlistStore.playlist = processPlaylist(listDate.value, tempList, false)
}

function onFileChange(evt: any) {
    const files = evt.target.files || evt.dataTransfer.files

    if (!files.length) {
        return
    }

    textFile.value = files
}

// Rundown import: the file is forwarded as-is — playlist JSON (engine
// format or bare array) or M3U/M3U8 text. The server detects the format,
// probes the sources and replaces the whole queue.
async function importToRundown(file: File) {
    rundownStore.isLoading = true

    try {
        const text = await file.text()
        const isJson = ['{', '['].includes(text.trimStart().charAt(0))
        const channel = configStore.channels[configStore.i]?.id

        await authFetch(`/api/rundown/${channel}/queue`, {
            method: 'POST',
            headers: isJson
                ? { ...configStore.contentType, ...authStore.authHeader }
                : { 'Content-Type': 'text/plain', ...authStore.authHeader },
            body: text,
        })

        await rundownStore.fetchQueue()
        indexStore.msgAlert('success', t('player.rundownUpdated'), 2)
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 4)
        await rundownStore.fetchQueue()
    } finally {
        rundownStore.isLoading = false
    }
}

// Rundown toolbar: search box and color filter feed the table's row
// visibility; the follow toggle opts into automatic scrolling to the live
// item (off by default); clearing replaces the queue through the import
// endpoint.
const rundownSearch = ref('')
const rundownColorFilter = ref('')
const rundownFollow = ref(false)

function selectValue(event: Event): string {
    return (event.target as HTMLSelectElement).value
}

async function clearRundown() {
    const confirmed = await confirmDialog({
        title: t('player.clearRundown'),
        message: t('player.clearRundownConfirm'),
    })

    if (!confirmed) return

    rundownStore.isLoading = true

    try {
        await authFetch(`/api/rundown/${configStore.channels[configStore.i]?.id}/queue`, {
            method: 'POST',
            headers: { 'content-type': 'application/json;charset=UTF-8', ...authStore.authHeader },
            body: JSON.stringify({ program: [] }),
        })

        await rundownStore.fetchQueue()
        indexStore.msgAlert('success', t('player.rundownUpdated'), 2)
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 4)
        await rundownStore.fetchQueue()
    } finally {
        rundownStore.isLoading = false
    }
}

async function importPlaylist(imp: boolean) {
    showImportModal.value = false

    if (imp) {
        if (!textFile.value || !textFile.value[0]) {
            return
        }

        if (configStore.playout.processing.mode === 'rundown') {
            await importToRundown(textFile.value[0])

            textFile.value = null

            return
        }

        const formData = new FormData()
        formData.append(textFile.value[0].name, textFile.value[0])

        playlistStore.isLoading = true
        await authFetch<any>(
            `/api/file/${configStore.channels[configStore.i]?.id}/import?file=${textFile.value[0].name}&date=${
                listDate.value
            }`,
            {
                method: 'PUT',
                headers: authStore.authHeader,
                body: formData,
            },
        )
            .then(async (response) => {
                indexStore.msgAlert('success', response, 2)
                await playlistStore.getPlaylist(listDate.value)
            })
            .catch((e: string) => {
                indexStore.msgAlert('error', e, 4)
            })
    }

    playlistStore.isLoading = false
    textFile.value = null
}

// Export the rundown queue as a day-agnostic playlist file: the queue is
// continuous and not bound to a calendar day. M3U keeps the file usable in
// any player, JSON mirrors the engine playlist format. Trimmed in/out
// points round-trip through the `#EXTFFP` comment tag, which other players
// ignore.
function rundownExportItems() {
    return rundownStore.items.map((item) => ({
        source: item.source,
        in: item.in,
        out: item.out,
        duration: item.duration,
        title: item.title ?? '',
        ad: item.ad,
        audio: item.audio,
        custom_filter: item.custom_filter,
    }))
}

function downloadTextFile(content: string, fileExtension: string, mediaType: string, fileName?: string) {
    const blob = new Blob([content], { type: mediaType })
    const url = URL.createObjectURL(blob)
    const link = document.createElement('a')

    link.href = url
    link.download =
        fileName ?? `rundown_${dayjs().tz(configStore.timezone).format('YYYY-MM-DD_HH-mm')}.${fileExtension}`
    link.click()
    URL.revokeObjectURL(url)
}

function downloadRundownPlaylist(format: 'm3u' | 'json') {
    if (rundownStore.items.length === 0) {
        return
    }

    const items = rundownExportItems()

    if (format === 'json') {
        downloadTextFile(JSON.stringify({ program: items }, null, 2), 'json', 'application/json')

        return
    }

    const lines = ['#EXTM3U']

    // Floor to milliseconds: rounding up could push values past the real
    // media duration and make the file fail validation on re-import.
    const trim = (value: number) => Math.floor(Math.max(0, value) * 1000) / 1000

    for (const item of items) {
        const title = (item.title || filename(item.source)).replace(/[\r\n]+/g, ' ')

        lines.push(`#EXTINF:${trim(item.out - item.in).toFixed(3)},${title}`)

        if (item.in > 0 || (item.duration > 0 && item.out < item.duration)) {
            lines.push(`#EXTFFP:${trim(item.in).toFixed(3)},${trim(item.out).toFixed(3)}`)
        }

        lines.push(item.source)
    }

    downloadTextFile(`${lines.join('\n')}\n`, 'm3u', 'audio/x-mpegurl')
}

/* ---------- EPG export ---------- */

/** Display name for an EPG entry: the title, or the file name without
 * extension. Newlines collapse so one entry stays one line. */
function epgTitle(item: { title?: string | null; source: string }) {
    const title = item.title || filename(item.source).replace(/\.[^./\\]+$/, '')

    return (title || item.source).replace(/[\r\n]+/g, ' ').trim()
}

function xmlEscape(text: string) {
    return text
        .replaceAll('&', '&amp;')
        .replaceAll('<', '&lt;')
        .replaceAll('>', '&gt;')
        .replaceAll('"', '&quot;')
        .replaceAll("'", '&apos;')
}

type EpgRawEntry = {
    start: ReturnType<typeof dayjs>
    stop: ReturnType<typeof dayjs>
    title: string
    source: string
    clipTitle: string
}

type EpgEntry = {
    start: ReturnType<typeof dayjs>
    stop: ReturnType<typeof dayjs>
    title: string
}

function epgBasename(source: string) {
    return source.split(/[\\/]/).pop() ?? source
}

/** Collapse consecutive items matching the same enabled group rule into one
 * programme, and apply remove/add rules to the exported titles. Transform
 * rules run first in list order (remove, then add), grouping matches on the
 * cleaned title. Missing rules leave items as-is. */
function groupEpgEntries(entries: EpgRawEntry[]): EpgEntry[] {
    const config = configStore.playout.epg_rules

    type CompiledEpgRule = {
        kind: 'group' | 'remove' | 'add'
        field: string
        regex: RegExp
        title: string
        text: string
        position: 'prepend' | 'append'
    }

    const rules: CompiledEpgRule[] = []

    for (const rule of config?.enable ? (config.rules ?? []) : []) {
        if (!rule.enabled) continue

        let regex: RegExp

        try {
            regex = new RegExp(rule.match.pattern)
        } catch {
            // Ignore rules whose pattern is not a valid JavaScript expression.
            continue
        }

        if (rule.kind === 'group' && !rule.title.trim()) continue
        if (rule.kind === 'add' && !rule.text.trim()) continue

        rules.push({
            kind: rule.kind,
            field: rule.match.field,
            regex,
            title: rule.title.trim(),
            text: rule.text.trim(),
            position: rule.position ?? 'append',
        })
    }

    if (!rules.length) return entries.map(({ start, stop, title }) => ({ start, stop, title }))

    const fieldText = (entry: EpgRawEntry, field: string, title: string) => {
        switch (field) {
            case 'path':
                return entry.source
            case 'title':
                return title
            default:
                return epgBasename(entry.source)
        }
    }

    // Remove rules strip every pattern match from the title; collapsing
    // whitespace cleans up the gap a removed tag leaves behind.
    const removeRules = rules.filter((rule) => rule.kind === 'remove')

    // Add rules append/prepend their static text when the pattern matches;
    // every matching rule fires, in list order.
    const addRules = rules.filter((rule) => rule.kind === 'add')

    const transformed = entries.map((entry) => {
        let title = entry.title

        for (const rule of removeRules) {
            title = title.replace(new RegExp(rule.regex.source, 'g'), '')
        }

        title = title.replace(/\s{2,}/g, ' ').trim()

        for (const rule of addRules) {
            if (rule.regex.test(fieldText(entry, rule.field, title))) {
                title =
                    rule.position === 'prepend'
                        ? `${rule.text} ${title}`.trim()
                        : `${title} ${rule.text}`.trim()
            }
        }

        return { ...entry, title }
    })

    const groupRules = rules.filter((rule) => rule.kind === 'group')

    if (!groupRules.length) {
        return transformed.map(({ start, stop, title }) => ({ start, stop, title }))
    }

    const matchIndex = (entry: (typeof transformed)[number]) => {
        for (let i = 0; i < groupRules.length; i++) {
            const rule = groupRules[i]!
            if (rule.regex.test(fieldText(entry, rule.field, entry.title))) return i
        }

        return -1
    }

    const out: EpgEntry[] = []
    let group: { index: number; start: EpgRawEntry['start']; stop: EpgRawEntry['stop'] } | null = null

    const flush = () => {
        if (!group) return
        out.push({ start: group.start, stop: group.stop, title: groupRules[group.index]!.title })
        group = null
    }

    for (const entry of transformed) {
        const index = matchIndex(entry)
        if (index < 0) {
            flush()
            out.push({ start: entry.start, stop: entry.stop, title: entry.title })
        } else if (group && group.index === index) {
            group.stop = entry.stop
        } else {
            flush()
            group = { index, start: entry.start, stop: entry.stop }
        }
    }
    flush()

    return out
}

/** Round programme start and stop times up to the next configured interval,
 * so a 5 minute interval turns a start of 11:53 into 11:55 and a stop of
 * 12:58 into 13:00. Applied after grouping, so a merged programme keeps a
 * single rounded pair, and stop stays at or after start. */
function roundEpgTimes(entries: EpgEntry[]): EpgEntry[] {
    const rounding = configStore.playout?.epg_rules?.rounding
    const minutes = Number(rounding?.minutes)

    if (!rounding?.enable || !Number.isFinite(minutes) || minutes < 1) return entries

    const step = Math.round(minutes) * 60

    const round = (time: EpgEntry['start']) => {
        const seconds = Math.ceil(time.valueOf() / 1000 / step) * step

        return dayjs(seconds * 1000).tz(configStore.timezone)
    }

    return entries.map((entry) => ({ ...entry, start: round(entry.start), stop: round(entry.stop) }))
}

/** Export the loaded schedule as an EPG file: XMLTV is the standard
 * interchange format, the text variant is a plain channel schedule
 * (`HH:MM Title`). Playlist mode exports the loaded day; rundown mode
 * exports the queue with its projected start times. */
function downloadEpg(format: 'xml' | 'txt') {
    const rundown = configStore.playout.processing.mode === 'rundown'

    const entries: EpgRawEntry[] = rundown
        ? rundownStore.items
              .filter((item) => item.source)
              .map((item) => ({
                  start: dayjs(item.begin_epoch * 1000).tz(configStore.timezone),
                  stop: dayjs(item.end_epoch * 1000).tz(configStore.timezone),
                  title: epgTitle(item),
                  source: item.source,
                  clipTitle: item.title ?? '',
              }))
        : playlistStore.playlist
              .filter((item) => item.source)
              .map((item) => {
                  const start = dayjs.tz(listDate.value, configStore.timezone).add(item.begin, 'second')

                  return {
                      start,
                      stop: start.add(Math.max(0, item.out - item.in), 'second'),
                      title: epgTitle(item),
                      source: item.source,
                      clipTitle: item.title ?? '',
                  }
              })

    if (!entries.length) return

    const grouped = roundEpgTimes(groupEpgEntries(entries))

    const baseName = rundown
        ? `epg_rundown_${dayjs().tz(configStore.timezone).format('YYYY-MM-DD_HH-mm')}`
        : `epg_${listDate.value}`

    if (format === 'txt') {
        const lines = grouped.map((entry) => `${entry.start.format('HH:mm')} ${entry.title}`)

        downloadTextFile(`${lines.join('\n')}\n`, 'txt', 'text/plain', `${baseName}.txt`)

        return
    }

    const channel = configStore.channels[configStore.i]
    const channelId = String(channel?.id ?? 1)

    const programmes = grouped
        .map(
            (entry) =>
                `    <programme start="${entry.start.format('YYYYMMDDHHmmss')} ${entry.start.format('ZZ')}"` +
                ` stop="${entry.stop.format('YYYYMMDDHHmmss')} ${entry.stop.format('ZZ')}" channel="${xmlEscape(channelId)}">\n` +
                `        <title>${xmlEscape(entry.title)}</title>\n` +
                `    </programme>`,
        )
        .join('\n')

    const xml =
        '<?xml version="1.0" encoding="UTF-8"?>\n' +
        '<!DOCTYPE tv SYSTEM "xmltv.dtd">\n' +
        '<tv generator-info-name="ffplayout">\n' +
        `    <channel id="${xmlEscape(channelId)}">\n` +
        `        <display-name>${xmlEscape(channel?.name ?? 'Channel')}</display-name>\n` +
        '    </channel>\n' +
        `${programmes}\n` +
        '</tv>\n'

    downloadTextFile(xml, 'xml', 'application/xml', `${baseName}.xml`)
}

async function savePlaylist(save: boolean) {
    showCopyModal.value = false

    if (save) {
        if (playlistStore.playlist.length === 0) {
            return
        }

        const saveList = processPlaylist(listDate.value, cloneDeep(playlistStore.playlist), true)

        await authFetch<any>(`/api/playlist/${configStore.channels[configStore.i]?.id}`, {
            method: 'POST',
            headers: { ...configStore.contentType, ...authStore.authHeader },
            body: JSON.stringify({
                channel: configStore.channels[configStore.i]?.name,
                date: targetDate.value,
                program: saveList,
            }),
        })
            .then((response: any) => {
                indexStore.msgAlert('success', response, 2)
            })
            .catch((e: any) => {
                if (e.status === 409) {
                    indexStore.msgAlert('warning', e.data, 2)
                } else {
                    indexStore.msgAlert('error', e, 4)
                }
            })
    }
}

async function deletePlaylist(del: boolean) {
    showDeleteModal.value = false

    if (del) {
        await authFetch(`/api/playlist/${configStore.channels[configStore.i]?.id}/${listDate.value}`, {
            method: 'DELETE',
            headers: { ...configStore.contentType, ...authStore.authHeader },
        }).then(() => {
            playlistStore.playlist = []
            indexStore.msgAlert('warning', t('player.deleteSuccess'), 2)
        })
    }
}
</script>
<!--
    Replace ONLY the <template> of your page with this one.
    Keep your existing <script setup> untouched (no new variables are needed).
    Requires in your main css:  @custom-variant short (@media (max-height: 520px));
-->
<template>
    <!--
        Normal screens: fixed viewport-height layout (dvh = ignores mobile browser bars).
        Short screens (landscape phones): the page grows and scrolls, so nothing gets clipped.
    -->
    <div
        class="flex flex-col h-[calc(100dvh-52px)] short:h-auto short:min-h-[calc(100dvh-52px)] pl-[env(safe-area-inset-left)] pr-[env(safe-area-inset-right)]"
    >
        <PlayerControl />
        <div class="flex justify-between p-1 shrink-0">
            <div class="h-8 flex">
                <!-- media drawer toggle: now available on every width -->
                <button
                    v-if="['playlist', 'rundown'].includes(configStore.playout.processing.mode)"
                    class="btn btn-sm"
                    :class="showMediaDrawer ? 'btn-primary' : 'btn-ghost'"
                    :title="t('player.mediaBrowser')"
                    @click="toggleMediaDrawer"
                >
                    <i class="bi-layout-sidebar-inset" />
                </button>
            </div>
            <div class="h-8 flex">
                <div class="text-warning flex-none flex justify-end p-2">
                    <div
                        v-if="firstLoad && beforeDayStart"
                        class="tooltip tooltip-right tooltip-warning"
                        :data-tip="t('player.dateYesterday')"
                    >
                        <SvgIcon name="warning" />
                    </div>
                </div>
                <VueDatePicker
                    v-if="
                        !configStore.playout.playlist.infinit &&
                        !['folder', 'rundown'].includes(configStore.playout.processing.mode)
                    "
                    v-model="listDate"
                    :hide-navigation="['time']"
                    :action-row="{ showCancel: false, showSelect: false, showPreview: false }"
                    :formats="{ day: 'dd', input: 'EEEE dd. LLL yyyy' }"
                    :time-config="{ enableTimePicker: false }"
                    model-type="yyyy-MM-dd"
                    auto-apply
                    class="rounded border border-base-content/30"
                    :locale="lang"
                    :dark="indexStore.darkMode"
                    :ui="{ input: 'input input-sm text-right pe-3!' }"
                    required
                    @update:model-value=";((beforeDayStart = false), (firstLoad = false))"
                />
            </div>
        </div>

        <!--
            Table area. On short screens it gets a definite height (almost a full screen)
            so you scroll down to it and then it fills the view.
        -->
        <div class="p-1 min-h-65 flex-1 short:flex-none short:h-[calc(100dvh-6rem)]">
            <Splitpanes
                v-if="['playlist', 'rundown'].includes(configStore.playout.processing.mode)"
                class="border border-base-content/30 rounded-sm shadow"
            >
                <!-- desktop / tablet: drawer is a resizable pane -->
                <Pane
                    v-if="width > 739 && showMediaDrawer"
                    class="relative h-full bg-base-300! rounded-s"
                    min-size="10"
                    max-size="60"
                    size="30"
                >
                    <MediaBrowser :preview="previewBrowserFile" closable @close="toggleMediaDrawer" />
                </Pane>
                <pane v-if="configStore.playout.processing.mode === 'playlist'">
                    <PlaylistTable ref="playlistTable" :edit-item="editPlaylistItem" :preview="setPreviewData" />
                </pane>
                <pane v-else>
                    <RundownTable
                        :edit-item="editRundownItem"
                        :preview="setPreviewData"
                        :search="rundownSearch"
                        :color-filter="rundownColorFilter"
                        :follow="rundownFollow"
                    />
                </pane>
            </Splitpanes>
            <div v-else class="h-full border border-b-2 border-base-content/30 rounded-sm shadow">
                <MediaBrowser :preview="previewBrowserFile" />
            </div>
        </div>

        <!-- phone: drawer is an overlay with a tap-to-close backdrop (below the 52px navbar) -->
        <template v-if="width <= 739 && showMediaDrawer && ['playlist', 'rundown'].includes(configStore.playout.processing.mode)">
            <div class="fixed inset-0 top-13 z-20 bg-black/40" @click="toggleMediaDrawer" />
            <div
                class="fixed top-13 bottom-0 left-0 z-30 w-[min(22rem,75vw)] pl-[env(safe-area-inset-left)] bg-base-300 shadow-xl border-r border-base-content/20"
            >
                <MediaBrowser :preview="previewBrowserFile" closable @close="toggleMediaDrawer" />
            </div>
        </template>

        <!-- ───────────── Rundown toolbar ───────────── -->
        <div
            v-if="configStore.playout.processing.mode === 'rundown'"
            class="min-h-16 short:min-h-12 flex flex-wrap items-center justify-between gap-2 p-3 short:p-1.5"
        >
            <div class="flex flex-wrap items-center gap-2 min-w-0">
                <input
                    v-model="rundownSearch"
                    type="search"
                    class="input input-sm w-36 sm:w-44 @md:w-64"
                    :placeholder="t('player.search')"
                />
                <select
                    :value="rundownColorFilter"
                    class="select select-sm w-32 sm:w-36"
                    @change="rundownColorFilter = selectValue($event)"
                >
                    <option value="">{{ t('player.noColorFilter') }}</option>
                    <option v-for="color in rundownColors" :key="color" :value="color">
                        {{ t(`player.color${color.charAt(0).toUpperCase()}${color.slice(1)}`) }}
                    </option>
                </select>
                <button
                    class="btn btn-sm"
                    :class="rundownFollow ? 'btn-primary' : 'btn-ghost'"
                    :title="t('player.followLive')"
                    @click="rundownFollow = !rundownFollow"
                >
                    <i class="bi-crosshair" />
                </button>
            </div>
            <div class="join flex shrink-0">
                <div class="dropdown dropdown-top dropdown-end">
                    <button tabindex="0" class="btn btn-sm btn-primary join-item" :title="t('player.epg')">
                        <i class="bi-calendar-week" />
                    </button>
                    <ul
                        tabindex="0"
                        class="dropdown-content menu z-10 w-36 bg-base-100 rounded-box border border-base-content/20 p-2 shadow"
                    >
                        <li>
                            <button @click="downloadEpg('xml')">XMLTV</button>
                        </li>
                        <li>
                            <button @click="downloadEpg('txt')">TXT</button>
                        </li>
                    </ul>
                </div>
                <div class="dropdown dropdown-top dropdown-end">
                    <button tabindex="0" class="btn btn-sm btn-primary join-item" :title="t('player.save')">
                        <i class="bi-download" />
                    </button>
                    <ul
                        tabindex="0"
                        class="dropdown-content menu z-10 w-36 bg-base-100 rounded-box border border-base-content/20 p-2 shadow"
                    >
                        <li>
                            <button @click="downloadRundownPlaylist('m3u')">M3U</button>
                        </li>
                        <li>
                            <button @click="downloadRundownPlaylist('json')">JSON</button>
                        </li>
                    </ul>
                </div>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.import')"
                    @click="showImportModal = true"
                >
                    <i class="bi-file-text" />
                </button>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.remote')"
                    @click="showSourceModal = true"
                >
                    <i class="bi-file-earmark-plus" />
                </button>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.reset')"
                    @click="rundownStore.fetchQueue()"
                >
                    <i class="bi-arrow-counterclockwise" />
                </button>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.clearRundown')"
                    @click="clearRundown()"
                >
                    <i class="bi-trash" />
                </button>
            </div>
        </div>

        <!-- ───────────── Playlist toolbar ───────────── -->
        <div
            v-if="configStore.playout.processing.mode === 'playlist'"
            class="min-h-16 short:min-h-12 flex justify-end p-3 short:p-1.5"
        >
            <div class="join flex flex-wrap justify-end gap-y-1">
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.copy')"
                    @click="showCopyModal = true"
                >
                    <i class="bi-files" />
                </button>
                <button
                    v-if="!configStore.playout.playlist.infinit"
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.loop')"
                    @click="loopClips()"
                >
                    <i class="bi-view-stacked" />
                </button>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.remote')"
                    @click="showSourceModal = true"
                >
                    <i class="bi-file-earmark-plus" />
                </button>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.import')"
                    @click="showImportModal = true"
                >
                    <i class="bi-file-text" />
                </button>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.generate')"
                    @click="(mediaStore.getTree('', true), (showPlaylistGenerator = true))"
                >
                    <i class="bi-sort-down-alt" />
                </button>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.reset')"
                    @click=";((playlistStore.playlist.length = 0), playlistTable.getPlaylist())"
                >
                    <i class="bi-arrow-counterclockwise" />
                </button>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.save')"
                    @click=";((targetDate = listDate), savePlaylist(true))"
                >
                    <i class="bi-download" />
                </button>
                <div class="dropdown dropdown-top dropdown-end">
                    <button tabindex="0" class="btn btn-sm btn-primary join-item" :title="t('player.epg')">
                        <i class="bi-calendar-week" />
                    </button>
                    <ul
                        tabindex="0"
                        class="dropdown-content menu z-10 w-36 bg-base-100 rounded-box border border-base-content/20 p-2 shadow"
                    >
                        <li>
                            <button @click="downloadEpg('xml')">XMLTV</button>
                        </li>
                        <li>
                            <button @click="downloadEpg('txt')">TXT</button>
                        </li>
                    </ul>
                </div>
                <button
                    class="btn btn-sm btn-primary join-item"
                    :title="t('player.deletePlaylist')"
                    @click="showDeleteModal = true"
                >
                    <i class="bi-trash" />
                </button>
            </div>
        </div>

        <!-- ───────────── Preview modal: 16:9 box limited by BOTH width and height ───────────── -->
        <GenericModal
            :show="showPreviewModal"
            :title="`${t('media.preview')}: ${previewName}`"
            :hide-buttons="true"
            :modal-action="closePlayer"
        >
            <div class="w-[min(64rem,100%,calc((100dvh-8rem)*16/9))] aspect-video">
                <VideoPlayer v-if="isVideo && previewSource" :src="previewSource.src" :type="previewSource.type" />
                <img v-else :src="previewUrl" class="w-full h-full object-contain" :alt="previewName" />
            </div>
        </GenericModal>

        <GenericModal :show="showCopyModal" :title="t('player.copyTo')" :modal-action="savePlaylist">
            <VueDatePicker
                v-model="targetDate"
                :clearable="false"
                :hide-navigation="['time']"
                :action-row="{ showCancel: false, showSelect: false, showPreview: false }"
                :formats="{ day: 'dd', input: 'EEEE dd. LLL yyyy' }"
                :time-config="{ enableTimePicker: false }"
                model-type="yyyy-MM-dd"
                auto-apply
                class="rounded border border-base-content/30"
                :locale="lang"
                :dark="indexStore.darkMode"
                :ui="{ input: 'input input-sm w-full text-right pe-3' }"
                required
            />
        </GenericModal>

        <!-- ───────────── Source modal: scrolls inside itself, 2 columns in landscape ───────────── -->
        <GenericModal
            :show="showSourceModal"
            :title="t('player.addEdit')"
            :modal-action="processSource"
            :confirm-disabled="inspectingSource || !graphicsValid || !trimValid || (splitCount > 0 && hasGraphics)"
        >
            <div
                class="w-[min(72rem,calc(100dvw-4.5rem))] pe-1"
            >
                <div v-if="inspectingSource" role="status" class="flex justify-center py-2">
                    <span class="loading loading-spinner loading-sm" :aria-label="t('fileBrowser.loading')" />
                </div>
                <fieldset :disabled="inspectingSource" class="space-y-4 short:space-y-2">
                    <!-- Trim preview: full width normally, narrower on short screens so it does not eat the height -->
                    <div class="short:max-w-xs short:mx-auto">
                        <TrimPreview
                            v-if="newSource.source"
                            v-model:in="newSource.in"
                            v-model:out="newSource.out"
                            :src="newSource.source"
                            :duration="newSource.duration"
                            @validity="trimValid = $event"
                        />
                    </div>

                    <div class="grid gap-4 md:grid-cols-2 landscape:grid-cols-2">
                        <div class="space-y-2">
                            <fieldset class="fieldset">
                                <legend class="fieldset-legend">{{ t('player.file') }}</legend>
                                <div class="join w-full">
                                    <input
                                        v-model="newSource.source"
                                        type="text"
                                        name="source"
                                        class="input input-sm join-item w-full min-w-0"
                                    />
                                    <button
                                        type="button"
                                        class="btn btn-sm join-item"
                                        :title="t('fileBrowser.title')"
                                        :aria-label="t('fileBrowser.title')"
                                        @click="sourceBrowserField = 'source'"
                                    >
                                        <i class="bi-folder2-open" />
                                    </button>
                                </div>
                            </fieldset>
                            <fieldset class="fieldset">
                                <legend class="fieldset-legend">{{ t('player.title') }}</legend>
                                <input
                                    v-model="newSource.title"
                                    type="text"
                                    name="title"
                                    class="input input-sm w-full"
                                />
                            </fieldset>
                            <fieldset class="fieldset">
                                <legend class="fieldset-legend">{{ t('player.audio') }}</legend>
                                <div class="join w-full">
                                    <input
                                        v-model="newSource.audio"
                                        type="text"
                                        name="audio"
                                        class="input input-sm join-item w-full min-w-0"
                                        :placeholder="t('player.audioSourcePlaceholder')"
                                    />
                                    <button
                                        type="button"
                                        class="btn btn-sm join-item"
                                        :title="t('fileBrowser.title')"
                                        :aria-label="t('fileBrowser.title')"
                                        @click="sourceBrowserField = 'audio'"
                                    >
                                        <i class="bi-folder2-open" />
                                    </button>
                                </div>
                            </fieldset>
                        </div>
                        <div class="space-y-2">
                            <div class="grid grid-cols-3 gap-2">
                                <fieldset class="fieldset">
                                    <legend class="fieldset-legend">{{ t('player.duration') }}</legend>
                                    <!-- In rundown mode the duration comes from the probed
                                 media; it is shown read-only to avoid drift. -->
                                    <TimePicker
                                        v-model="newSource.duration"
                                        :disabled="configStore.playout.processing.mode === 'rundown'"
                                    />
                                </fieldset>
                                <fieldset class="fieldset">
                                    <legend class="fieldset-legend">{{ t('player.in') }}</legend>
                                    <TimePicker v-model="newSource.in" />
                                </fieldset>
                                <fieldset class="fieldset">
                                    <legend class="fieldset-legend">{{ t('player.out') }}</legend>
                                    <TimePicker v-model="newSource.out" />
                                </fieldset>
                            </div>
                            <fieldset class="fieldset rounded-box w-full">
                                <label class="fieldset-label text-base-content">
                                    <input v-model="newSource.ad" type="checkbox" class="checkbox" />
                                    {{ t('player.ad') }}
                                </label>
                            </fieldset>

                            <!-- Rundown-only operator fields -->
                            <template v-if="configStore.playout.processing.mode === 'rundown'">
                                <fieldset class="fieldset">
                                    <legend class="fieldset-legend">{{ t('player.customFilter') }}</legend>
                                    <input
                                        v-model="newSource.custom_filter"
                                        type="text"
                                        class="input input-sm w-full"
                                        :placeholder="t('player.customFilterPlaceholder')"
                                    />
                                </fieldset>
                                <fieldset class="fieldset">
                                    <legend class="fieldset-legend">{{ t('player.note') }}</legend>
                                    <textarea
                                        v-model="newSource.note"
                                        rows="2"
                                        class="textarea textarea-sm w-full"
                                        :placeholder="t('player.notePlaceholder')"
                                    />
                                </fieldset>
                                <fieldset class="fieldset">
                                    <legend class="fieldset-legend">{{ t('player.colorLabel') }}</legend>
                                    <div class="flex items-center gap-2">
                                        <i
                                            v-if="newSource.color"
                                            class="bi-circle-fill shrink-0"
                                            :class="rundownColorClass(newSource.color)"
                                        />
                                        <select
                                            :value="newSource.color ?? ''"
                                            class="select select-sm w-full"
                                            @change="newSource.color = selectValue($event)"
                                        >
                                            <option value="">{{ t('player.noColor') }}</option>
                                            <option v-for="color in rundownColors" :key="color" :value="color">
                                                {{ t(`player.color${color.charAt(0).toUpperCase()}${color.slice(1)}`) }}
                                            </option>
                                        </select>
                                    </div>
                                </fieldset>
                            </template>

                            <template v-if="configStore.playout.processing.mode !== 'rundown'">
                                <hr class="h-px my-1 bg-base-content/20 border-0" />
                                <h4 class="font-bold">{{ t('player.splitVideo') }}</h4>
                                <fieldset class="fieldset">
                                    <legend class="fieldset-legend">{{ t('player.cuts') }}</legend>
                                    <input
                                        v-model="splitCount"
                                        :disabled="hasGraphics"
                                        type="number"
                                        min="0"
                                        step="1"
                                        class="input input-sm w-full"
                                        @change="splitClip"
                                    />
                                </fieldset>
                                <p v-if="hasGraphics" class="text-sm text-base-content/70">
                                    {{ t('graphicsEditor.splitHelp') }}
                                </p>
                                <div v-for="time in splitTimes" :key="time.id" class="form-control mt-2">
                                    <TimePicker v-model="time.val" />
                                </div>
                            </template>
                        </div>
                    </div>

                    <!-- Graphics editor (playlist mode only) -->
                    <fieldset
                        v-if="configStore.playout.processing.mode !== 'rundown'"
                        :disabled="splitCount > 0"
                        class="min-w-0"
                    >
                        <p v-if="splitCount > 0" class="text-sm text-base-content/70">
                            {{ t('graphicsEditor.splitHelp') }}
                        </p>
                        <PlaylistGraphicsEditor
                            v-if="showSourceModal"
                            v-model="newSource.graphics"
                            :duration="Math.max(0, newSource.out - newSource.in)"
                            :load="loadSourcePaths"
                            :channel="configStore.channels[configStore.i]?.id"
                            @validity="graphicsValid = $event"
                        />
                    </fieldset>
                </fieldset>
            </div>
        </GenericModal>

        <FileBrowserModal
            :show="Boolean(sourceBrowserField)"
            :initial-path="sourceBrowserPath"
            path-format="absolute"
            :extensions="configStore.playout.storage.extensions"
            :load="loadSourcePaths"
            @select="selectSourcePath"
            @close="sourceBrowserField = undefined"
        />

        <GenericModal :show="showImportModal" :title="t('player.import')" :modal-action="importPlaylist">
            <input type="file" class="file-input file-input-sm w-full" multiple @change="onFileChange" />
        </GenericModal>

        <GenericModal :show="showDeleteModal" title="Delete Program" :modal-action="deletePlaylist">
            <span>
                {{ t('player.deleteFrom') }} <strong>{{ listDate }}</strong>
            </span>
        </GenericModal>

        <PlaylistGenerator v-if="showPlaylistGenerator" :close="closeGenerator" />
    </div>
</template>