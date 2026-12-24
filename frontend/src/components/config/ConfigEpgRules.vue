<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { cloneDeep } from 'es-toolkit/object'
import { useI18n } from 'vue-i18n'

import { confirmDialog } from '@/composables/confirm'
import { useConfig } from '@/stores/config'
import { useIndex } from '@/stores/index'
import type { EpgRule, EpgRules, EpgRuleField, EpgRuleKind, EpgRulePosition } from '@/types/playout_config'

const { t } = useI18n()
const configStore = useConfig()
const indexStore = useIndex()

const fields: EpgRuleField[] = ['basename', 'path', 'title']
const kinds: EpgRuleKind[] = ['remove', 'add', 'group']
const positions: EpgRulePosition[] = ['prepend', 'append']

const defaultRounding = () => ({ enable: false, minutes: 5 })

const rules = ref<EpgRules>({ enable: false, rounding: defaultRounding(), rules: [] })
const saved = ref('')
const busy = ref(false)
const search = ref('')
const sample = ref('')
const dragIndex = ref<number | null>(null)
const overIndex = ref<number | null>(null)
let uid = 0

function newId() {
    return `rule-${Date.now().toString(36)}-${uid++}`
}

function serialize() {
    return JSON.stringify(rules.value)
}

const dirty = computed(() => serialize() !== saved.value)

function loadFromStore() {
    const source = cloneDeep(configStore.playout?.epg_rules ?? { enable: false, rounding: defaultRounding(), rules: [] })
    // configs saved before rounding existed have no value for it
    if (!source.rounding) source.rounding = defaultRounding()
    // ids are internal: never ask the user to type them
    for (const rule of source.rules) if (!rule.id?.trim()) rule.id = newId()
    rules.value = source
    saved.value = serialize()
}

function fieldLabel(field: EpgRuleField) {
    switch (field) {
        case 'path':
            return t('epgRules.fieldPath')
        case 'title':
            return t('epgRules.fieldTitle')
        default:
            return t('epgRules.fieldBasename')
    }
}

/* ---------- list actions ---------- */

function addRule() {
    if (!rules.value.enable) rules.value.enable = true
    search.value = ''

    rules.value.rules.push({
        id: newId(),
        enabled: true,
        kind: 'remove',
        match: { field: 'basename', pattern: '' },
        title: '',
        text: '',
        position: 'append',
    })

    // focus the new pattern input
    requestAnimationFrame(() => {
        const inputs = document.querySelectorAll<HTMLInputElement>('[data-pattern-input]')
        inputs[inputs.length - 1]?.focus()
        inputs[inputs.length - 1]?.scrollIntoView({ block: 'center', behavior: 'smooth' })
    })
}

async function removeRule(index: number) {
    const rule = rules.value.rules[index]
    if (!rule) return
    const name = rule.title.trim() || rule.match.pattern.trim() || `#${index + 1}`
    if (!(await confirmDialog({ message: t('epgRules.removeConfirm', { name }) }))) return
    rules.value.rules.splice(index, 1)
}

function duplicateRule(index: number) {
    const copy = cloneDeep(rules.value.rules[index]!)
    copy.id = newId()
    rules.value.rules.splice(index + 1, 0, copy)
}

function moveRule(from: number, to: number) {
    const list = rules.value.rules
    if (from === to || to < 0 || to >= list.length) return
    const [rule] = list.splice(from, 1)
    if (rule) list.splice(to, 0, rule)
}

function setAllEnabled(value: boolean) {
    for (const rule of rules.value.rules) rule.enabled = value
}

async function removeDisabled() {
    closeMenu()
    if (!disabledCount.value) return
    if (!(await confirmDialog({ message: t('epgRules.removeDisabledConfirm', { n: disabledCount.value }) }))) return
    rules.value.rules = rules.value.rules.filter((rule) => rule.enabled)
}

function closeMenu() {
    ;(document.activeElement as HTMLElement | null)?.blur()
}

/* ---------- drag & drop ---------- */

const canDrag = computed(() => !search.value.trim())

function onDragStart(event: DragEvent, index: number) {
    dragIndex.value = index
    if (event.dataTransfer) {
        event.dataTransfer.effectAllowed = 'move'
        const row = (event.target as HTMLElement).closest('li')
        if (row) event.dataTransfer.setDragImage(row, 16, 16)
    }
}

function onDragOver(index: number) {
    if (dragIndex.value !== null) overIndex.value = index
}

function onDrop(index: number) {
    if (dragIndex.value !== null) moveRule(dragIndex.value, index)
    onDragEnd()
}

function onDragEnd() {
    dragIndex.value = null
    overIndex.value = null
}

/* ---------- validation ---------- */

type RuleIssue = { pattern?: string; title?: string; text?: string }

const ruleIssues = computed<RuleIssue[]>(() =>
    rules.value.rules.map((rule) => {
        const issue: RuleIssue = {}
        if (!rule.match.pattern.trim()) issue.pattern = t('epgRules.issuePatternShort')
        else {
            try {
                new RegExp(rule.match.pattern)
            } catch {
                issue.pattern = t('epgRules.issueRegexShort')
            }
        }

        if (rule.kind === 'group' && !rule.title.trim()) issue.title = t('epgRules.issueTitleShort')

        if (rule.kind === 'add' && !rule.text.trim()) issue.text = t('epgRules.issueTextShort')

        return issue
    }),
)

const issueCount = computed(() =>
    ruleIssues.value.filter((i) => i.pattern || i.title || i.text).length + (roundingIssue.value ? 1 : 0),
)

/* ---------- rounding ---------- */

const roundingIssue = computed(() => {
    const minutes = Number(rules.value.rounding?.minutes)

    return (
        !!rules.value.rounding?.enable &&
        (!Number.isFinite(minutes) || minutes < 1 || minutes > 1440 || Math.round(minutes) !== minutes)
    )
})

/* ---------- tester ---------- */

const sampleValues = computed<Record<EpgRuleField, string>>(() => {
    const path = sample.value.trim()
    const basename = path.split(/[\\/]/).pop() ?? ''
    return { path, basename, title: basename.replace(/\.[^.]+$/, '') }
})

/** The exported title for the sample: remove rules strip every match, then
 * every matching add rule prepends or appends its text. */
const transformedTitle = computed(() => {
    if (!sample.value.trim()) return ''

    let title = sampleValues.value.title

    for (const rule of rules.value.rules) {
        if (!rule.enabled || rule.kind !== 'remove' || !rule.match.pattern.trim()) continue

        try {
            title = title.replace(new RegExp(rule.match.pattern, 'g'), '')
        } catch {
            // Invalid patterns are surfaced by the validation, not here.
        }
    }

    title = title.replace(/\s{2,}/g, ' ').trim()

    for (const rule of rules.value.rules) {
        if (!rule.enabled || rule.kind !== 'add' || !rule.match.pattern.trim() || !rule.text.trim()) continue

        try {
            if (new RegExp(rule.match.pattern).test(sampleValues.value[rule.match.field])) {
                title =
                    rule.position === 'prepend'
                        ? `${rule.text.trim()} ${title}`.trim()
                        : `${title} ${rule.text.trim()}`.trim()
            }
        } catch {
            // Invalid patterns are surfaced by the validation, not here.
        }
    }

    return title
})

const matchedIndex = computed(() => {
    if (!sample.value.trim()) return -1

    return rules.value.rules.findIndex((rule) => {
        if (!rule.enabled || rule.kind !== 'group' || !rule.match.pattern.trim() || !rule.title.trim()) {
            return false
        }

        try {
            return new RegExp(rule.match.pattern).test(
                rule.match.field === 'title' ? transformedTitle.value : sampleValues.value[rule.match.field],
            )
        } catch {
            return false
        }
    })
})

/* ---------- filtering ---------- */

const visible = computed(() => {
    const q = search.value.trim().toLowerCase()
    const all = rules.value.rules.map((rule, index) => ({ rule, index }))
    if (!q) return all

    return all.filter(({ rule }) => {
        const haystack = `${rule.match.pattern} ${rule.title} ${rule.text}`.toLowerCase()

        return haystack.includes(q)
    })
})

const activeCount = computed(() => rules.value.rules.filter((r) => r.enabled).length)
const disabledCount = computed(() => rules.value.rules.length - activeCount.value)

/* ---------- save / discard ---------- */

async function save() {
    if (busy.value || issueCount.value) return

    const payload: EpgRules = {
        enable: rules.value.enable,
        rounding: {
            enable: rules.value.rounding?.enable ?? false,
            minutes: Math.max(0, Math.round(Number(rules.value.rounding?.minutes) || 0)),
        },
        rules: rules.value.rules.map((rule: EpgRule) => ({
            id: rule.id.trim(),
            enabled: rule.enabled,
            kind: rule.kind ?? 'group',
            match: { field: rule.match.field, pattern: rule.match.pattern },
            title: rule.title.trim(),
            text: (rule.text ?? '').trim(),
            position: rule.position ?? 'append',
        })),
    }

    busy.value = true
    try {
        await configStore.setPlayoutConfig({ ...configStore.playoutSaved, epg_rules: payload }, 'epg_rules')
        configStore.playout.epg_rules = cloneDeep(payload)
        configStore.playoutSaved.epg_rules = cloneDeep(payload)
        rules.value = cloneDeep(payload)
        saved.value = serialize()
        indexStore.msgAlert('success', t('config.updatePlayoutSuccess'), 2)
    } catch (error) {
        indexStore.msgAlert('error', error instanceof Error ? error.message : String(error), 3)
    } finally {
        busy.value = false
    }
}

async function discard() {
    if (dirty.value && !(await confirmDialog({ message: t('epgRules.discardConfirm') }))) return
    loadFromStore()
}

function dirtyGuard(event: BeforeUnloadEvent) {
    if (!dirty.value) return
    event.preventDefault()
    event.returnValue = ''
}

watch(() => configStore.playout, loadFromStore)
watch(() => configStore.channels[configStore.i]?.id, loadFromStore, { immediate: true })

onMounted(() => window.addEventListener('beforeunload', dirtyGuard))
onBeforeUnmount(() => window.removeEventListener('beforeunload', dirtyGuard))
</script>

<template>
    <div class="w-full max-w-6xl pb-24">
        <h2 class="pt-3 text-3xl">{{ t('config.epgRules') }}</h2>
        <div class="mt-4 whitespace-pre-line text-base-content/80">{{ t('epgRules.help') }}</div>

        <label class="flex items-center gap-3 mt-6">
            <input v-model="rules.enable" type="checkbox" class="toggle" />
            <span class="font-medium">{{ t('epgRules.enable') }}</span>
        </label>
        <p class="text-sm mt-1 mb-2 text-base-content/70">{{ t('epgRules.enableHelp') }}</p>
        <p class="text-sm mb-5 text-base-content/70">{{ t('epgRules.example') }}</p>

        <!-- Programme time rounding -->
        <div class="rounded-box border border-base-300 bg-base-200/40 p-3 mb-5">
            <label class="flex items-center gap-3">
                <input v-model="rules.rounding.enable" type="checkbox" class="toggle" />
                <span class="font-medium">{{ t('epgRules.roundingEnable') }}</span>
            </label>
            <div v-if="rules.rounding.enable" class="flex flex-wrap items-center gap-2 mt-3">
                <span class="text-sm text-base-content/70">{{ t('epgRules.roundingInterval') }}</span>
                <input
                    v-model="rules.rounding.minutes"
                    type="number"
                    min="1"
                    max="1440"
                    step="1"
                    class="input input-sm w-24"
                    :class="{ 'input-error': roundingIssue }"
                    :aria-label="t('epgRules.roundingInterval')"
                />
                <span class="text-sm text-base-content/70">{{ t('epgRules.roundingUnit') }}</span>
            </div>
            <p v-if="roundingIssue" class="mt-1 text-xs text-error">{{ t('epgRules.roundingIssue') }}</p>
            <p class="text-sm mt-1 text-base-content/70">{{ t('epgRules.roundingHelp') }}</p>
        </div>

        <!-- Toolbar -->
        <div class="flex flex-wrap items-center gap-2 mb-3">
            <button type="button" class="btn btn-sm btn-primary" @click="addRule">
                <i class="bi-plus-lg" /> {{ t('epgRules.addRule') }}
            </button>

            <label class="input input-sm w-full sm:w-64">
                <i class="bi-search opacity-60" />
                <input v-model="search" type="search" :placeholder="t('epgRules.search')" />
            </label>

            <span class="text-sm text-base-content/70">
                {{ t('epgRules.counts', { active: activeCount, total: rules.rules.length }) }}
            </span>

            <div class="grow" />

            <div class="dropdown dropdown-end">
                <button type="button" tabindex="0" class="btn btn-sm btn-ghost" :disabled="!rules.rules.length">
                    {{ t('epgRules.bulk') }} <i class="bi-chevron-down text-xs" />
                </button>
                <ul tabindex="0" class="dropdown-content menu bg-base-100 rounded-box border border-base-300 z-20 w-56 p-1 shadow">
                    <li><a @click="setAllEnabled(true); closeMenu()">{{ t('epgRules.enableAll') }}</a></li>
                    <li><a @click="setAllEnabled(false); closeMenu()">{{ t('epgRules.disableAll') }}</a></li>
                    <li :class="{ 'menu-disabled': !disabledCount }">
                        <a @click="removeDisabled()">
                            {{ t('epgRules.removeDisabled', { n: disabledCount }) }}
                        </a>
                    </li>
                </ul>
            </div>
        </div>

        <!-- Tester -->
        <div v-if="rules.rules.length" class="rounded-box border border-base-300 bg-base-200/40 p-3 mb-3">
            <label class="flex flex-wrap items-center gap-2">
                <span class="text-sm font-medium">{{ t('epgRules.test') }}</span>
                <input
                    v-model="sample"
                    type="text"
                    class="input input-sm grow font-mono"
                    spellcheck="false"
                    :placeholder="t('epgRules.testPlaceholder')"
                />
            </label>
            <p v-if="sample.trim()" class="text-sm mt-2" :class="matchedIndex >= 0 ? 'text-success' : 'text-base-content/70'">
                {{
                    matchedIndex >= 0
                        ? t('epgRules.testMatch', { n: matchedIndex + 1, title: rules.rules[matchedIndex]?.title })
                        : t('epgRules.testNone')
                }}
            </p>
            <p v-if="sample.trim()" class="text-sm mt-1 text-base-content/70">
                {{ t('epgRules.testTitle', { title: transformedTitle || '—' }) }}
            </p>
        </div>

        <!-- Empty states -->
        <div v-if="!rules.rules.length" class="rounded-box border border-dashed border-base-300 p-8 text-center">
            <p class="text-base-content/70 mb-3">{{ t('epgRules.empty') }}</p>
            <button type="button" class="btn btn-sm btn-primary" @click="addRule">
                {{ t('epgRules.addRule') }}
            </button>
        </div>
        <p v-else-if="!visible.length" class="text-base-content/70 py-6 text-center">
            {{ t('epgRules.noResults') }}
        </p>

        <!-- Column header (desktop) -->
        <div
            v-if="visible.length"
            class="hidden lg:grid gap-2 px-2 pb-1 text-xs text-base-content/60 lg:grid-cols-[1.5rem_2rem_2.5rem_8rem_8rem_minmax(0,1fr)_minmax(0,1fr)_auto]"
        >
            <span />
            <span>#</span>
            <span />
            <span>{{ t('epgRules.kind') }}</span>
            <span>{{ t('epgRules.field') }}</span>
            <span>{{ t('epgRules.pattern') }}</span>
            <span>{{ t('epgRules.ruleValue') }}</span>
            <span class="w-16" />
        </div>

        <!-- Rules -->
        <ul class="flex flex-col gap-1.5">
            <li
                v-for="{ rule, index } in visible"
                :key="rule.id"
                class="grid items-start gap-2 rounded-box border bg-base-100 p-2 transition-colors
                       grid-cols-[1.5rem_2.5rem_minmax(0,1fr)_auto]
                       lg:grid-cols-[1.5rem_2rem_2.5rem_8rem_8rem_minmax(0,1fr)_minmax(0,1fr)_auto]"
                :class="[
                    matchedIndex === index ? 'border-success bg-success/10' : 'border-base-300',
                    !rule.enabled && 'opacity-60',
                    dragIndex === index && 'opacity-40',
                    overIndex === index && dragIndex !== index && 'border-primary',
                ]"
                @dragover.prevent="onDragOver(index)"
                @drop.prevent="onDrop(index)"
            >
                <!-- drag handle -->
                <span
                    class="flex h-8 items-center justify-center text-base-content/50"
                    :class="canDrag ? 'cursor-grab active:cursor-grabbing' : 'opacity-30 cursor-not-allowed'"
                    :draggable="canDrag"
                    :title="canDrag ? t('epgRules.drag') : t('epgRules.dragDisabled')"
                    @dragstart="onDragStart($event, index)"
                    @dragend="onDragEnd"
                >
                    <i class="bi-grip-vertical" />
                </span>

                <!-- position -->
                <span class="hidden lg:flex h-8 items-center text-sm text-base-content/60 tabular-nums">
                    {{ index + 1 }}
                </span>

                <!-- enabled -->
                <label class="flex h-8 items-center" :title="t('epgRules.enabled')">
                    <input v-model="rule.enabled" type="checkbox" class="toggle toggle-sm" />
                </label>

                <!-- kind -->
                <select
                    v-model="rule.kind"
                    class="select select-sm w-24 col-start-3 lg:col-start-4 lg:w-full"
                    :aria-label="t('epgRules.kind')"
                >
                    <option v-for="kind in kinds" :key="kind" :value="kind">
                        {{ t(`epgRules.kind${kind[0]!.toUpperCase()}${kind.slice(1)}`) }}
                    </option>
                </select>

                <!-- actions -->
                <div class="flex h-8 items-center justify-end gap-0.5 row-start-1 col-start-4 lg:col-start-8">
                    <button
                        type="button"
                        class="btn btn-ghost btn-xs"
                        :title="t('epgRules.remove')"
                        @click="removeRule(index)"
                    >
                        <i class="bi-trash" />
                    </button>
                    <div class="dropdown dropdown-end">
                        <button type="button" tabindex="0" class="btn btn-ghost btn-xs">
                            <i class="bi-three-dots-vertical" />
                        </button>
                        <ul
                            tabindex="0"
                            class="dropdown-content menu bg-base-100 rounded-box border border-base-300 z-20 w-44 p-1 shadow"
                        >
                            <li :class="{ 'menu-disabled': index === 0 }">
                                <a @click="index > 0 && (moveRule(index, index - 1), closeMenu())">
                                    <i class="bi-arrow-up" /> {{ t('epgRules.moveUp') }}
                                </a>
                            </li>
                            <li :class="{ 'menu-disabled': index === rules.rules.length - 1 }">
                                <a
                                    @click="
                                        index < rules.rules.length - 1 && (moveRule(index, index + 1), closeMenu())
                                    "
                                >
                                    <i class="bi-arrow-down" /> {{ t('epgRules.moveDown') }}
                                </a>
                            </li>
                            <li>
                                <a @click="duplicateRule(index); closeMenu()">
                                    <i class="bi-copy" /> {{ t('epgRules.duplicate') }}
                                </a>
                            </li>
                        </ul>
                    </div>
                </div>

                <!-- field (remove rules act on the title, so they need no field) -->
                <select
                    v-if="rule.kind !== 'remove'"
                    v-model="rule.match.field"
                    class="select select-sm w-28 grow col-span-2 col-start-3 row-start-2
                           lg:col-span-1 lg:col-start-5 lg:row-start-1 lg:w-full"
                    :aria-label="t('epgRules.field')"
                >
                    <option v-for="field in fields" :key="field" :value="field">
                        {{ fieldLabel(field) }}
                    </option>
                </select>

                <!-- pattern -->
                <div class="col-span-4 row-start-3 lg:col-span-1 lg:col-start-6 lg:row-start-1">
                    <input
                        v-model="rule.match.pattern"
                        data-pattern-input
                        type="text"
                        class="input input-sm w-full font-mono"
                        :class="{ 'input-error': ruleIssues[index]?.pattern }"
                        :placeholder="rule.kind === 'remove' ? t('epgRules.patternRemove') : t('epgRules.pattern')"
                        :aria-label="t('epgRules.pattern')"
                        spellcheck="false"
                    />
                    <p v-if="ruleIssues[index]?.pattern" class="mt-0.5 text-xs text-error">
                        {{ ruleIssues[index]?.pattern }}
                    </p>
                </div>

                <!-- value: group title, or add text with position -->
                <div class="col-span-4 row-start-4 lg:col-span-1 lg:col-start-7 lg:row-start-1">
                    <template v-if="rule.kind === 'group'">
                        <input
                            v-model="rule.title"
                            type="text"
                            class="input input-sm w-full"
                            :class="{ 'input-error': ruleIssues[index]?.title }"
                            :placeholder="t('epgRules.ruleTitle')"
                            :aria-label="t('epgRules.ruleTitle')"
                        />
                        <p v-if="ruleIssues[index]?.title" class="mt-0.5 text-xs text-error">
                            {{ ruleIssues[index]?.title }}
                        </p>
                    </template>
                    <template v-else-if="rule.kind === 'add'">
                        <div class="flex gap-2">
                            <input
                                v-model="rule.text"
                                type="text"
                                class="input input-sm w-full"
                                :class="{ 'input-error': ruleIssues[index]?.text }"
                                :placeholder="t('epgRules.ruleText')"
                                :aria-label="t('epgRules.ruleText')"
                            />
                            <select
                                v-model="rule.position"
                                class="select select-sm w-28"
                                :aria-label="t('epgRules.position')"
                            >
                                <option v-for="pos in positions" :key="pos" :value="pos">
                                    {{ t(`epgRules.position${pos[0]!.toUpperCase()}${pos.slice(1)}`) }}
                                </option>
                            </select>
                        </div>
                        <p v-if="ruleIssues[index]?.text" class="mt-0.5 text-xs text-error">
                            {{ ruleIssues[index]?.text }}
                        </p>
                    </template>
                </div>
            </li>
        </ul>

        <p v-if="rules.rules.length" class="mt-3 text-xs text-base-content/60">
            {{ t('epgRules.patternHelp') }} · {{ t('epgRules.ruleTitleHelp') }}
        </p>

        <!-- Sticky save bar -->
        <div
            class="sticky bottom-0 z-10 mt-6 -mx-2 flex flex-wrap items-center gap-3 border-t border-base-300 bg-base-100/95 px-2 py-3 backdrop-blur"
        >
            <span class="text-sm" :class="issueCount ? 'text-error' : 'text-base-content/70'">
                <template v-if="issueCount">{{ t('epgRules.issuesCount', { n: issueCount }) }}</template>
                <template v-else>{{ dirty ? t('epgRules.unsaved') : t('epgRules.saved') }}</template>
            </span>
            <div class="grow" />
            <button type="button" class="btn btn-sm btn-ghost" :disabled="!dirty || busy" @click="discard">
                {{ t('epgRules.discard') }}
            </button>
            <button
                type="button"
                class="btn btn-sm btn-primary"
                :disabled="!dirty || busy || issueCount > 0"
                @click="save"
            >
                {{ t('config.save') }}
            </button>
        </div>
    </div>
</template>