<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { cloneDeep } from 'es-toolkit/object'
import { useI18n } from 'vue-i18n'
import { authFetch } from '@/composables/authFetch'
import { confirmDialog } from '@/composables/confirm'
import { useManualGraphicsControl } from '@/composables/manualGraphics'
import { useAuth } from '@/stores/auth'
import { useConfig } from '@/stores/config'
import type { GraphicsAutomation, GraphicsAutomationRule } from '@/types/playout_config'

type Kind = 'visibility' | 'take' | 'text' | 'clear' | 'clear_all' | 'running' | 'update'
type Filter = 'all' | 'enabled' | 'disabled' | 'invalid'

interface Action {
    uid: number
    kind: Kind
    at: string
    layer: number
    visible: boolean
    running: boolean
    source: string
    text: string
    extra: Record<string, unknown>
}

interface Rule {
    uid: number
    id: string
    enabled: boolean
    field: 'basename' | 'path' | 'title' | 'ad'
    pattern: string
    actions: Action[]
}

const kinds: Record<Kind, string> = {
    visibility: 'graphicsAutomation.actionVisibility',
    take: 'graphicsAutomation.actionTake',
    text: 'graphicsAutomation.actionText',
    clear: 'graphicsAutomation.actionClear',
    clear_all: 'graphicsAutomation.actionClearAll',
    running: 'graphicsAutomation.actionRunning',
    update: 'graphicsAutomation.actionUpdate',
}

const needsLayer = (kind: Kind) => kind !== 'clear_all'
const hasDetails = (kind: Kind) => kind === 'visibility' || kind === 'running' || kind === 'take' || kind === 'text'

const { t, te } = useI18n()

// English fallbacks so the editor is readable even before translations are added
const fallbacks: Record<string, string> = {
    ruleId: 'Rule ID',
    searchRules: 'Search rules…',
    filter: 'Filter',
    filterAll: 'All',
    filterEnabled: 'Enabled',
    filterDisabled: 'Disabled',
    filterInvalid: 'Invalid',
    ruleCount: '{shown} of {total} rules',
    actionCount: '{count} actions',
    enableShown: 'Enable all',
    disableShown: 'Disable all',
    noMatches: 'No rules match.',
    selectRule: 'Select a rule to edit it.',
    moveUp: 'Move up (higher priority)',
    moveDown: 'Move down (lower priority)',
    duplicateRule: 'Duplicate rule',
    duplicateAction: 'Duplicate action',
    actions: 'Actions',
    noActions: 'No actions yet.',
    sortByTime: 'Sort by time',
    show: 'Show',
    hide: 'Hide',
    start: 'Start',
    stop: 'Stop',
    seconds: 'sec',
    atHint: 'Seconds after the file starts playing, or at its end.',
    takeHint: 'Graphic source, e.g. a template name or a file path.',
    issueId: 'Rule ID is empty or already used.',
    issueNoActions: 'Add at least one action.',
    issueAction: 'Action {n}: invalid {field}.',
    fixIssues: 'Fix {count} rule(s) with errors before saving.',
    invalidCount: '{count} rule(s) with errors',
    discard: 'Discard changes',
    discardConfirm: 'Discard all unsaved changes?',
    unsaved: 'Unsaved changes',
    allSaved: 'All changes saved',
    testTitle: 'Test a file name',
    ruleEnabledTitle: 'Enable or disable this rule',
    matchBadge: 'match',
    priority: 'Priority: the first enabled matching rule wins',
    showRule: 'Show rule',
    layerWord: 'layer',
}

function L(key: string, params: Record<string, unknown> = {}): string {
    const full = `graphicsAutomation.editor.${key}`
    if (te(full)) return t(full, params)
    return (fallbacks[key] ?? key).replace(/\{(\w+)\}/g, (_, k) => String(params[k] ?? ''))
}

const config = useConfig()
const auth = useAuth()
const channel = computed(() => config.channels[config.i]?.id)
const graphics = useManualGraphicsControl(() => channel.value, authFetch)
const layerOptions = computed(() =>
    (graphics.status.value?.layers ?? []).map((layer) => ({
        value: layer.layer,
        label: layer.name || t('graphicsAutomation.customLayer', { layer: layer.layer }),
    })),
)

const rules = ref<Rule[]>([])
const enable = ref(false)
const loaded = ref(false)
const busy = ref(false)
const saved = ref(false)
const error = ref('')

const selectedUid = ref<number | null>(null)
const search = ref('')
const filter = ref<Filter>('all')
const reloadToken = ref(0)
const savedSnapshot = ref('')

const testSource = ref('')
const testResult = ref<{ rule: string | null; captures: Record<string, string>; events: unknown[] } | null>(null)

let generation = 0
let uid = 0

const locked = computed(() => !loaded.value || busy.value || auth.role === 'user')

// ---------- helpers ----------

function parseNumber(text: string, field: string): number {
    const trimmed = text.trim()
    const value = Number(trimmed)
    if (!trimmed || !Number.isFinite(value)) {
        throw new Error(t('graphicsAutomation.invalidNumber', { field }))
    }
    return value
}

const isEnd = (at: string) => at.trim().toLowerCase() === 'end'

// 'end' actions sort after everything else
const atOrder = (v: unknown) => (String(v).trim().toLowerCase() === 'end' ? Infinity : Number(v) || 0)
function byTime(a: unknown, b: unknown): number {
    const x = atOrder(a)
    const y = atOrder(b)
    return x === y ? 0 : x < y ? -1 : 1
}

function blankAction(): Action {
    return {
        uid: uid++,
        kind: 'visibility',
        at: '0',
        layer: 1,
        visible: true,
        running: true,
        source: '',
        text: '',
        extra: {},
    }
}

function actionFromServer(raw: unknown): Action {
    const a = blankAction()
    if (typeof raw !== 'object' || raw === null) return a

    const { action, at, layer, visible, source, ...extra } = raw as Record<string, unknown>

    if (action === 'start' || action === 'stop') {
        a.kind = 'running'
        a.running = action === 'start'
    } else if (typeof action === 'string' && action in kinds) {
        a.kind = action as Kind
    }
    a.at = at === undefined ? '0' : String(at)
    const layerValue = Number(layer)
    if (Number.isFinite(layerValue)) a.layer = layerValue
    a.visible = visible === true || visible === 'true' || visible === '{{visible}}' || visible === '{visible}'
    a.source = source === undefined ? '' : String(source)
    if (a.kind === 'take' && /^text:\/\//i.test(a.source)) {
        a.kind = 'text'
        a.text =
            typeof (extra.text as { text?: unknown } | undefined)?.text === 'string'
                ? (extra.text as { text: string }).text
                : ''
    }
    a.extra = extra

    return a
}

function actionToServer(a: Action): Record<string, unknown> {
    const out: Record<string, unknown> = {
        ...a.extra,
        at: isEnd(a.at) ? 'end' : parseNumber(a.at, t('graphicsAutomation.at')),
        action: a.kind === 'running' ? (a.running ? 'start' : 'stop') : a.kind === 'text' ? 'take' : a.kind,
    }

    if (needsLayer(a.kind)) {
        if (!Number.isSafeInteger(a.layer) || a.layer < 0) {
            throw new Error(t('graphicsAutomation.missingField', { field: t('graphicsAutomation.layer') }))
        }
        out.layer = a.layer
    }
    if (a.kind === 'visibility') out.visible = a.visible
    if (a.kind === 'take') {
        if (!a.source.trim()) {
            throw new Error(t('graphicsAutomation.missingField', { field: t('graphicsAutomation.source') }))
        }
        out.source = a.source.trim()
    }
    if (a.kind === 'text') {
        if (!a.text.trim()) {
            throw new Error(t('graphicsAutomation.missingField', { field: t('graphicsAutomation.textContent') }))
        }
        out.source = 'text://'
        const settings = (a.extra.text as { text?: unknown } | undefined) ?? {}
        out.text = { ...settings, text: a.text }
    }

    return out
}

function newRule(): Rule {
    let n = rules.value.length + 1
    while (rules.value.some((r) => r.id === `rule-${n}`)) n++

    return {
        uid: uid++,
        id: `rule-${n}`,
        enabled: true,
        field: 'basename',
        pattern: '',
        actions: [blankAction()],
    }
}

function serialize() {
    const rulesPayload = rules.value.map((rule) => ({
        id: rule.id,
        enabled: rule.enabled,
        field: rule.field,
        pattern: rule.pattern,
        actions: rule.actions.map((action) => {
            const { uid: _ignored, ...rest } = action
            void _ignored

            return rest
        }),
    }))

    return JSON.stringify({ enable: enable.value, rules: rulesPayload })
}

// ---------- validation (per field, so the UI can point at the exact problem) ----------

function onAtMode(action: Action, event: Event) {
    const mode = (event.target as HTMLSelectElement).value
    action.at = mode === 'end' ? 'end' : '0'
}

function actionErrors(a: Action) {
    const at = a.at.trim().toLowerCase()
    return {
        at: !at || (at !== 'end' && !Number.isFinite(Number(at))),
        layer: needsLayer(a.kind) && (!Number.isSafeInteger(a.layer) || a.layer < 0),
        source: a.kind === 'take' && !a.source.trim(),
        text: a.kind === 'text' && !a.text.trim(),
    }
}

const actionHasError = (a: Action) => Object.values(actionErrors(a)).some(Boolean)

function ruleIssues(rule: Rule): string[] {
    const issues: string[] = []
    if (!rule.pattern.trim()) issues.push(t('graphicsAutomation.invalidPattern'))
    if (!rule.id.trim() || rules.value.some((r) => r.uid !== rule.uid && r.id === rule.id)) {
        issues.push(L('issueId'))
    }
    if (!rule.actions.length) issues.push(L('issueNoActions'))
    rule.actions.forEach((action, i) => {
        const e = actionErrors(action)
        if (e.at) issues.push(L('issueAction', { n: i + 1, field: t('graphicsAutomation.at') }))
        if (e.layer) issues.push(L('issueAction', { n: i + 1, field: t('graphicsAutomation.layer') }))
        if (e.source) issues.push(L('issueAction', { n: i + 1, field: t('graphicsAutomation.source') }))
        if (e.text) issues.push(L('issueAction', { n: i + 1, field: t('graphicsAutomation.textContent') }))
    })
    return issues
}

const issuesByUid = computed(() => new Map(rules.value.map((r) => [r.uid, ruleIssues(r)])))
const invalidCount = computed(() => [...issuesByUid.value.values()].filter((i) => i.length).length)
const dirty = computed(() => loaded.value && serialize() !== savedSnapshot.value)

// ---------- list filtering / selection ----------

const visibleRules = computed(() => {
    const q = search.value.trim().toLowerCase()
    return rules.value.filter((r) => {
        if (filter.value === 'enabled' && !r.enabled) return false
        if (filter.value === 'disabled' && r.enabled) return false
        if (filter.value === 'invalid' && !issuesByUid.value.get(r.uid)?.length) return false
        if (!q) return true
        return r.id.toLowerCase().includes(q) || r.pattern.toLowerCase().includes(q)
    })
})

const selected = computed(() => rules.value.find((r) => r.uid === selectedUid.value) ?? null)
const selectedIssues = computed(() => (selected.value ? (issuesByUid.value.get(selected.value.uid) ?? []) : []))
const canReorder = computed(() => !search.value.trim() && filter.value === 'all')

function addRule() {
    const rule = newRule()
    rules.value.push(rule)
    selectedUid.value = rule.uid
    search.value = ''
    filter.value = 'all'
}

function duplicateRule(rule: Rule) {
    const copy = cloneDeep(rule)
    copy.uid = uid++
    for (const action of copy.actions) action.uid = uid++
    let n = 2
    while (rules.value.some((r) => r.id === `${rule.id}-${n}`)) n++
    copy.id = `${rule.id}-${n}`
    rules.value.splice(rules.value.indexOf(rule) + 1, 0, copy)
    selectedUid.value = copy.uid
}

function removeRule(rule: Rule) {
    const index = rules.value.indexOf(rule)
    rules.value.splice(index, 1)
    selectedUid.value = (rules.value[index] ?? rules.value[index - 1])?.uid ?? null
}

function moveRule(rule: Rule, delta: -1 | 1) {
    const from = rules.value.indexOf(rule)
    const to = from + delta
    if (to < 0 || to >= rules.value.length) return
    rules.value.splice(to, 0, rules.value.splice(from, 1)[0]!)
}

const rankByUid = computed(() => new Map(rules.value.map((r, i) => [r.uid, i])))
const matchedUid = computed(() =>
    testResult.value?.rule ? (rules.value.find((r) => r.id === testResult.value?.rule)?.uid ?? null) : null,
)
const dragUid = ref<number | null>(null)

function dropOn(target: Rule) {
    const from = rules.value.findIndex((r) => r.uid === dragUid.value)
    const to = rules.value.indexOf(target)
    dragUid.value = null
    if (from < 0 || to < 0 || from === to || !canReorder.value || locked.value) return
    rules.value.splice(to, 0, rules.value.splice(from, 1)[0]!)
}

function setEnabledForVisible(value: boolean) {
    for (const rule of visibleRules.value) rule.enabled = value
}

function addAction(rule: Rule) {
    const last = rule.actions.at(-1)
    const action = blankAction()
    if (last) {
        action.layer = last.layer
        if (!isEnd(last.at) && Number.isFinite(Number(last.at))) action.at = String(Number(last.at) + 1)
    }
    rule.actions.push(action)
}

function duplicateAction(rule: Rule, index: number) {
    const copy = cloneDeep(rule.actions[index]!)
    copy.uid = uid++
    rule.actions.splice(index + 1, 0, copy)
}

function removeAction(rule: Rule, index: number) {
    rule.actions.splice(index, 1)
}

function sortActions(rule: Rule) {
    rule.actions.sort((a, b) => byTime(a.at, b.at))
}

// ---------- load ----------

watch(
    () => [channel.value, reloadToken.value] as const,
    async ([id], _, onCleanup) => {
        const version = ++generation
        const controller = new AbortController()
        onCleanup(() => {
            generation++
            controller.abort()
        })

        loaded.value = false
        saved.value = false
        error.value = ''
        testResult.value = null
        graphics.reset()
        if (id === undefined) return
        void graphics.refresh()

        try {
            const actual = await authFetch<PlayoutConfigExt>(`/api/playout/config/${id}`, { signal: controller.signal })
            if (version !== generation) return

            const automation = actual.graphics_automation ?? { enable: false, rules: [] }
            enable.value = automation.enable
            rules.value = automation.rules.map((r) => ({
                uid: uid++,
                id: r.id,
                enabled: r.enabled,
                field: r.match.field,
                pattern: r.match.pattern,
                actions: r.graphics.map(actionFromServer),
            }))
            selectedUid.value = rules.value[0]?.uid ?? null
            savedSnapshot.value = serialize()
            loaded.value = true
        } catch (reason) {
            if (!controller.signal.aborted && version === generation)
                error.value = reason instanceof Error ? reason.message : String(reason)
        }
    },
    { immediate: true },
)

function warnUnsaved(event: BeforeUnloadEvent) {
    if (dirty.value) event.preventDefault()
}
function onShortcut(event: KeyboardEvent) {
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
        event.preventDefault()
        if (dirty.value) void save()
    }
}
onMounted(() => {
    window.addEventListener('beforeunload', warnUnsaved)
    window.addEventListener('keydown', onShortcut)
})
onBeforeUnmount(() => {
    window.removeEventListener('beforeunload', warnUnsaved)
    window.removeEventListener('keydown', onShortcut)
    clearTimeout(testTimer)
    graphics.reset()
})

// ---------- save / test ----------

function build(silent = false): GraphicsAutomation | null {
    if (invalidCount.value) {
        if (silent) return null
        error.value = L('fixIssues', { count: invalidCount.value })
        const firstBad = rules.value.find((r) => issuesByUid.value.get(r.uid)?.length)
        if (firstBad) selectedUid.value = firstBad.uid
        return null
    }

    try {
        const out: GraphicsAutomationRule[] = rules.value.map((rule) => {
            const list = rule.actions.map(actionToServer)
            list.sort((a, b) => byTime(a.at, b.at))

            return {
                id: rule.id,
                enabled: rule.enabled,
                match: { field: rule.field, pattern: rule.pattern.trim() },
                graphics: list,
            }
        })

        return { enable: enable.value, rules: out }
    } catch (reason) {
        error.value = reason instanceof Error ? reason.message : String(reason)
        return null
    }
}

async function save() {
    if (locked.value) return
    error.value = ''
    const automation = build()
    if (!automation || !channel.value) return

    const version = generation
    busy.value = true
    saved.value = false
    try {
        await config.setPlayoutConfig(
            { ...config.playoutSaved, graphics_automation: automation },
            'graphics_automation',
        )
        if (version !== generation) return
        config.playoutSaved.graphics_automation = cloneDeep(automation)
        config.playout.graphics_automation = cloneDeep(automation)
        savedSnapshot.value = serialize()
        saved.value = true
    } catch (reason) {
        if (version === generation) error.value = reason instanceof Error ? reason.message : String(reason)
    } finally {
        if (version === generation) busy.value = false
    }
}

async function discard() {
    if (dirty.value && !(await confirmDialog({ message: L('discardConfirm') }))) return
    reloadToken.value++
}

let testTimer: ReturnType<typeof setTimeout> | undefined
watch(testSource, () => {
    clearTimeout(testTimer)
    if (!testSource.value) {
        testResult.value = null
        return
    }
    testTimer = setTimeout(() => void runTest(true), 350)
})

async function runTest(silent = false) {
    if (!testSource.value || !channel.value) return
    if (!silent) error.value = ''
    const automation = build(silent)
    if (!automation) return

    const version = generation
    testResult.value = null
    try {
        const result = await authFetch<NonNullable<typeof testResult.value>>(
            `/api/graphics/${channel.value}/automation/preview`,
            {
                method: 'POST',
                headers: { 'Content-Type': 'application/json' },
                body: JSON.stringify({ source: testSource.value, title: null, ad: false, config: automation }),
            },
        )
        if (version === generation) testResult.value = result
    } catch (reason) {
        if (version === generation && !silent) error.value = reason instanceof Error ? reason.message : String(reason)
    }
}

function showMatchedRule() {
    const rule = rules.value.find((r) => r.id === testResult.value?.rule)
    if (!rule) return
    search.value = ''
    filter.value = 'all'
    selectedUid.value = rule.uid
}

// One readable line per preview event instead of a raw JSON dump
function describeEvent(raw: unknown): string {
    if (typeof raw !== 'object' || raw === null) return String(raw)
    const e = raw as Record<string, unknown>
    const at = e.at === 'end' ? t('graphicsAutomation.atEnd') : `${e.at ?? 0} ${L('seconds')}`
    const parts = [at, String(e.action ?? '')]
    if (e.layer !== undefined) {
        const layer = layerOptions.value.find((o) => o.value === Number(e.layer))
        parts.push(layer?.label ?? `${L('layerWord')} ${e.layer}`)
    }
    if (e.visible !== undefined) parts.push(e.visible ? L('show') : L('hide'))
    if (typeof e.source === 'string' && e.source) parts.push(e.source)
    return parts.join('  ·  ')
}
</script>

<template>
    <form class="max-w-6xl mx-auto grid gap-4" @submit.prevent="save">
        <p>{{ t('graphicsAutomation.help') }}</p>
        <details class="bg-base-200 rounded-box p-4">
            <summary class="cursor-pointer font-medium">{{ t('graphicsAutomation.howTitle') }}</summary>
            <div class="grid gap-2 mt-2 text-sm">
                <p class="whitespace-pre-line">{{ t('graphicsAutomation.howSteps') }}</p>
                <p class="whitespace-pre-line text-base-content/80">{{ t('graphicsAutomation.howExample') }}</p>
            </div>
        </details>
        <p v-if="error" role="alert" class="text-error">{{ error }}</p>
        <p v-if="saved && !dirty" role="status" class="text-success">{{ t('config.updatePlayoutSuccess') }}</p>

        <label class="flex gap-2 items-center">
            <input v-model="enable" type="checkbox" class="toggle" :disabled="locked" />
            {{ t('graphicsAutomation.enable') }}
        </label>

        <div class="grid gap-4 items-start md:grid-cols-[minmax(0,20rem)_minmax(0,1fr)]">
            <!-- ===== Rule list (master) ===== -->
            <aside class="grid gap-2 min-w-0 md:sticky md:top-2">
                <div class="flex gap-2">
                    <input
                        v-model="search"
                        type="search"
                        class="input input-sm grow min-w-0 w-full"
                        :placeholder="L('searchRules')"
                        :aria-label="L('searchRules')"
                    />
                    <select v-model="filter" class="select select-sm w-28 shrink-0" :aria-label="L('filter')">
                        <option value="all">{{ L('filterAll') }}</option>
                        <option value="enabled">{{ L('filterEnabled') }}</option>
                        <option value="disabled">{{ L('filterDisabled') }}</option>
                        <option value="invalid">{{ L('filterInvalid') }}</option>
                    </select>
                </div>

                <div class="flex flex-wrap items-center justify-between gap-x-2 text-xs text-base-content/70">
                    <span>{{ L('ruleCount', { shown: visibleRules.length, total: rules.length }) }}</span>
                    <span class="flex gap-2">
                        <button type="button" class="link" :disabled="locked" @click="setEnabledForVisible(true)">
                            {{ L('enableShown') }}
                        </button>
                        <button type="button" class="link" :disabled="locked" @click="setEnabledForVisible(false)">
                            {{ L('disableShown') }}
                        </button>
                    </span>
                </div>

                <ul
                    class="menu menu-sm bg-base-200 rounded-box p-1 flex-nowrap max-h-[60vh] overflow-y-auto overflow-x-hidden w-full min-w-0"
                >
                    <li v-if="!rules.length" class="p-3 text-sm text-base-content/70">
                        {{ t('graphicsAutomation.noRules') }}
                    </li>
                    <li v-else-if="!visibleRules.length" class="p-3 text-sm text-base-content/70">
                        {{ L('noMatches') }}
                    </li>
                    <li
                        v-for="rule in visibleRules"
                        :key="rule.uid"
                        :draggable="canReorder && !locked"
                        @dragstart="dragUid = rule.uid"
                        @dragend="dragUid = null"
                        @dragover.prevent
                        @drop.prevent="dropOn(rule)"
                    >
                        <div
                            role="button"
                            tabindex="0"
                            class="flex items-center gap-2 min-w-0"
                            :class="{ 'menu-active': rule.uid === selectedUid, 'opacity-60': !rule.enabled }"
                            :aria-current="rule.uid === selectedUid"
                            @click="selectedUid = rule.uid"
                            @keydown.enter.prevent="selectedUid = rule.uid"
                        >
                            <input
                                v-model="rule.enabled"
                                type="checkbox"
                                class="toggle toggle-xs shrink-0"
                                :disabled="locked"
                                :title="L('ruleEnabledTitle')"
                                :aria-label="t('graphicsAutomation.ruleEnabled')"
                                @click.stop
                            />
                            <span class="grid min-w-0 grow gap-0">
                                <span class="flex items-center gap-1 min-w-0">
                                    <i
                                        v-if="issuesByUid.get(rule.uid)?.length"
                                        class="bi-exclamation-triangle-fill text-warning shrink-0"
                                        :title="issuesByUid.get(rule.uid)?.join('\n')"
                                    />
                                    <span class="font-mono text-sm truncate">{{ rule.pattern || '…' }}</span>
                                    <span v-if="rule.uid === matchedUid" class="badge badge-success badge-xs shrink-0">
                                        {{ L('matchBadge') }}
                                    </span>
                                </span>
                                <span class="flex items-center gap-1 text-xs text-base-content/60 min-w-0">
                                    <span class="truncate">{{ rule.id }}</span>
                                    <span class="badge badge-ghost badge-xs shrink-0">{{ rule.field }}</span>
                                    <span class="shrink-0">{{ L('actionCount', { count: rule.actions.length }) }}</span>
                                </span>
                            </span>
                            <span class="text-xs text-base-content/50 shrink-0" :title="L('priority')">
                                #{{ (rankByUid.get(rule.uid) ?? 0) + 1 }}
                            </span>
                        </div>
                    </li>
                </ul>

                <button type="button" class="btn btn-sm" :disabled="locked" @click="addRule">
                    <i class="bi-plus-lg" /> {{ t('graphicsAutomation.addRule') }}
                </button>
            </aside>

            <!-- ===== Right column ===== -->
            <section class="grid gap-4 min-w-0">
                <!-- Quick test: first, so you can edit a rule and check it without scrolling -->
                <details class="bg-base-200 rounded-box p-4" open>
                    <summary class="cursor-pointer font-medium">{{ L('testTitle') }}</summary>
                    <div class="grid gap-2 mt-2">
                        <div class="flex gap-2 items-end">
                            <label class="fieldset grow">
                                <span>{{ t('graphicsAutomation.previewSource') }}</span>
                                <input
                                    v-model="testSource"
                                    type="text"
                                    class="input input-sm w-full"
                                    @keydown.enter.prevent="runTest()"
                                />
                            </label>
                            <button type="button" class="btn btn-sm" :disabled="!loaded" @click="runTest()">
                                {{ t('graphicsAutomation.previewRun') }}
                            </button>
                        </div>
                        <template v-if="testResult">
                            <p v-if="testResult.rule" role="status" class="text-success">
                                {{ t('graphicsAutomation.previewMatch', { rule: testResult.rule }) }}
                                <button type="button" class="link ml-2" @click="showMatchedRule">
                                    {{ L('showRule') }}
                                </button>
                            </p>
                            <p v-else role="status">{{ t('graphicsAutomation.previewNoMatch') }}</p>
                            <ol
                                v-if="testResult.rule && testResult.events.length"
                                class="grid gap-1 text-sm font-mono max-h-64 overflow-y-auto"
                            >
                                <li
                                    v-for="(event, i) in testResult.events"
                                    :key="i"
                                    class="rounded bg-base-100 px-2 py-1"
                                >
                                    {{ describeEvent(event) }}
                                </li>
                            </ol>
                        </template>
                    </div>
                </details>

                <!-- ===== Rule editor (detail) ===== -->
                <fieldset
                    v-if="selected"
                    :disabled="locked"
                    class="grid gap-3 border border-base-content/20 rounded-box p-4"
                >
                    <div class="flex flex-wrap gap-2 items-end">
                        <label class="fieldset">
                            <span>{{ L('ruleId') }}</span>
                            <input v-model="selected.id" type="text" required class="input input-sm w-40 font-mono" />
                        </label>
                        <label class="flex gap-2 items-center pb-2">
                            <input v-model="selected.enabled" type="checkbox" class="toggle toggle-sm" />
                            {{ t('graphicsAutomation.ruleEnabled') }}
                        </label>
                        <span class="grow" />
                        <div class="join">
                            <button
                                type="button"
                                class="btn btn-sm btn-ghost join-item"
                                :disabled="!canReorder"
                                :title="L('moveUp')"
                                :aria-label="L('moveUp')"
                                @click="moveRule(selected, -1)"
                            >
                                <i class="bi-arrow-up" />
                            </button>
                            <button
                                type="button"
                                class="btn btn-sm btn-ghost join-item"
                                :disabled="!canReorder"
                                :title="L('moveDown')"
                                :aria-label="L('moveDown')"
                                @click="moveRule(selected, 1)"
                            >
                                <i class="bi-arrow-down" />
                            </button>
                            <button
                                type="button"
                                class="btn btn-sm btn-ghost join-item"
                                :title="L('duplicateRule')"
                                :aria-label="L('duplicateRule')"
                                @click="duplicateRule(selected)"
                            >
                                <i class="bi-copy" />
                            </button>
                            <button
                                type="button"
                                class="btn btn-sm btn-error join-item"
                                :title="t('graphicsAutomation.removeRule')"
                                :aria-label="t('graphicsAutomation.removeRule')"
                                @click="removeRule(selected)"
                            >
                                <i class="bi-trash" />
                            </button>
                        </div>
                    </div>

                    <div class="flex gap-2 items-end">
                        <label class="fieldset grow">
                            <span>{{ t('graphicsAutomation.pattern') }}</span>
                            <input
                                v-model="selected.pattern"
                                type="text"
                                required
                                placeholder="Tag"
                                class="input input-sm w-full font-mono"
                                :class="{ 'input-error': !selected.pattern.trim() }"
                            />
                        </label>
                        <label class="fieldset">
                            <span>{{ t('graphicsAutomation.matchField') }}</span>
                            <select v-model="selected.field" class="select select-sm">
                                <option value="basename">{{ t('graphicsAutomation.fieldBasename') }}</option>
                                <option value="path">{{ t('graphicsAutomation.fieldPath') }}</option>
                                <option value="title">{{ t('graphicsAutomation.fieldTitle') }}</option>
                                <option value="ad">{{ t('graphicsAutomation.fieldAd') }}</option>
                            </select>
                        </label>
                    </div>
                    <p class="text-sm text-base-content/80">{{ t('graphicsAutomation.patternHelp') }}</p>

                    <ul v-if="selectedIssues.length" class="text-sm text-warning list-disc pl-5">
                        <li v-for="issue in selectedIssues" :key="issue">{{ issue }}</li>
                    </ul>

                    <!-- Actions: one card per action, reads like a sentence -->
                    <div class="flex items-center justify-between">
                        <h3 class="font-medium">
                            {{ L('actions') }}
                            <span class="badge badge-ghost badge-sm">{{ selected.actions.length }}</span>
                        </h3>
                        <div class="flex gap-1">
                            <button type="button" class="btn btn-xs btn-ghost" @click="sortActions(selected)">
                                <i class="bi-sort-numeric-down" /> {{ L('sortByTime') }}
                            </button>
                            <button type="button" class="btn btn-xs" @click="addAction(selected)">
                                <i class="bi-plus-lg" /> {{ t('graphicsAutomation.addAction') }}
                            </button>
                        </div>
                    </div>

                    <ol class="grid gap-2">
                        <li v-if="!selected.actions.length" class="text-sm text-base-content/70 p-3">
                            {{ L('noActions') }}
                        </li>

                        <li
                            v-for="(action, i) in selected.actions"
                            :key="action.uid"
                            class="grid gap-2 rounded-box bg-base-200/60 p-3 border"
                            :class="actionHasError(action) ? 'border-error/50' : 'border-transparent'"
                        >
                            <div class="flex flex-wrap items-center gap-2">
                                <span class="badge badge-neutral badge-sm">{{ i + 1 }}</span>

                                <!-- When -->
                                <div class="join">
                                    <select
                                        :value="isEnd(action.at) ? 'end' : 'start'"
                                        class="select select-sm join-item w-28"
                                        :aria-label="t('graphicsAutomation.at')"
                                        :title="L('atHint')"
                                        @change="onAtMode(action, $event)"
                                    >
                                        <option value="start">{{ t('graphicsAutomation.atStart') }}</option>
                                        <option value="end">{{ t('graphicsAutomation.atEnd') }}</option>
                                    </select>
                                    <label
                                        v-if="!isEnd(action.at)"
                                        class="input input-sm join-item w-28 gap-1"
                                        :class="{ 'input-error': actionErrors(action).at }"
                                        :title="L('atHint')"
                                    >
                                        <span class="text-base-content/60">+</span>
                                        <input
                                            v-model="action.at"
                                            type="text"
                                            inputmode="decimal"
                                            class="w-full"
                                            :aria-label="t('graphicsAutomation.at')"
                                        />
                                        <span class="text-base-content/60">{{ L('seconds') }}</span>
                                    </label>
                                </div>

                                <i class="bi-arrow-right text-base-content/40" />

                                <!-- What -->
                                <select
                                    v-model="action.kind"
                                    class="select select-sm w-44"
                                    :aria-label="t('graphicsAutomation.action')"
                                >
                                    <option v-for="(label, kind) in kinds" :key="kind" :value="kind">
                                        {{ t(label) }}
                                    </option>
                                </select>

                                <!-- Where (single layer control) -->
                                <select
                                    v-if="needsLayer(action.kind)"
                                    v-model.number="action.layer"
                                    class="select select-sm w-40"
                                    :class="{ 'select-error': actionErrors(action).layer }"
                                    :aria-label="t('graphicsAutomation.layer')"
                                >
                                    <option v-for="o in layerOptions" :key="o.value" :value="o.value">
                                        {{ o.label }}
                                    </option>
                                    <option
                                        v-if="!layerOptions.some((o) => o.value === action.layer)"
                                        :value="action.layer"
                                    >
                                        {{ t('graphicsAutomation.customLayer', { layer: action.layer }) }}
                                    </option>
                                </select>

                                <span class="grow" />

                                <div class="join">
                                    <button
                                        type="button"
                                        class="btn btn-sm btn-ghost join-item"
                                        :title="L('duplicateAction')"
                                        :aria-label="L('duplicateAction')"
                                        @click="duplicateAction(selected, i)"
                                    >
                                        <i class="bi-copy" />
                                    </button>
                                    <button
                                        type="button"
                                        class="btn btn-sm btn-ghost join-item"
                                        :title="t('graphicsAutomation.removeAction')"
                                        :aria-label="t('graphicsAutomation.removeAction')"
                                        @click="removeAction(selected, i)"
                                    >
                                        <i class="bi-x-lg" />
                                    </button>
                                </div>
                            </div>

                            <!-- Details, with the hint directly under the field -->
                            <div v-if="hasDetails(action.kind)" class="grid gap-1 pl-8">
                                <select
                                    v-if="action.kind === 'visibility'"
                                    v-model="action.visible"
                                    class="select select-sm w-40"
                                    :aria-label="t('graphicsAutomation.visible')"
                                >
                                    <option :value="true">{{ L('show') }}</option>
                                    <option :value="false">{{ L('hide') }}</option>
                                </select>

                                <select
                                    v-else-if="action.kind === 'running'"
                                    v-model="action.running"
                                    class="select select-sm w-40"
                                    :aria-label="t('graphicsAutomation.running')"
                                >
                                    <option :value="true">{{ L('start') }}</option>
                                    <option :value="false">{{ L('stop') }}</option>
                                </select>

                                <template v-else-if="action.kind === 'take'">
                                    <input
                                        v-model="action.source"
                                        type="text"
                                        class="input input-sm w-full font-mono"
                                        :class="{ 'input-error': actionErrors(action).source }"
                                        :placeholder="t('graphicsAutomation.source')"
                                        :aria-label="t('graphicsAutomation.source')"
                                    />
                                    <p class="text-xs text-base-content/70">{{ L('takeHint') }}</p>
                                </template>

                                <template v-else>
                                    <textarea
                                        v-model="action.text"
                                        rows="3"
                                        class="textarea textarea-sm w-full font-mono"
                                        :class="{ 'textarea-error': actionErrors(action).text }"
                                        :placeholder="t('graphicsAutomation.textContent')"
                                        :aria-label="t('graphicsAutomation.textContent')"
                                    />
                                    <p class="text-xs text-base-content/70">{{ t('graphicsAutomation.textHint') }}</p>
                                </template>
                            </div>
                        </li>
                    </ol>
                </fieldset>

                <div
                    v-else
                    class="border border-dashed border-base-content/30 rounded-box p-8 text-center text-base-content/70"
                >
                    {{ rules.length ? L('selectRule') : t('graphicsAutomation.noRules') }}
                </div>
            </section>
        </div>

        <!-- Save bar: always rendered so the layout never jumps -->
        <div
            class="sticky bottom-3 z-10 flex flex-wrap items-center gap-x-4 gap-y-2 rounded-box border px-4 py-2 shadow-lg backdrop-blur transition-colors"
            :class="dirty ? 'bg-base-200/95 border-warning/60' : 'bg-base-200/80 border-base-content/10'"
            role="status"
        >
            <span v-if="dirty" class="flex items-center gap-2 text-sm font-medium">
                <span class="inline-block size-2 rounded-full bg-warning" />
                {{ L('unsaved') }}
            </span>
            <span v-else class="flex items-center gap-2 text-sm text-base-content/70">
                <i class="bi-check-circle text-success" />
                {{ L('allSaved') }}
            </span>

            <button
                v-if="invalidCount"
                type="button"
                class="flex items-center gap-1 text-sm text-warning link link-hover"
                @click="selectedUid = rules.find((r) => issuesByUid.get(r.uid)?.length)?.uid ?? selectedUid"
            >
                <i class="bi-exclamation-triangle-fill" />
                {{ L('invalidCount', { count: invalidCount }) }}
            </button>

            <span class="grow" />

            <button type="button" class="btn btn-sm btn-ghost" :disabled="locked || !dirty" @click="discard">
                {{ L('discard') }}
            </button>
            <button type="submit" class="btn btn-sm btn-primary" :disabled="locked || !dirty">
                <span v-if="busy" class="loading loading-spinner loading-xs" />
                {{ t('config.save') }}
                <kbd class="kbd kbd-xs hidden sm:inline-flex">Ctrl S</kbd>
            </button>
        </div>
    </form>
</template>
