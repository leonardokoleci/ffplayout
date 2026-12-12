<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { authFetch } from '@/composables/authFetch'

const model = defineModel<string | null>()
const { t } = useI18n()

const open = ref(false)
const query = ref('')
const loading = ref(false)
const failed = ref(false)
const families = ref<string[]>([])
const root = ref<HTMLElement>()
const search = ref<HTMLInputElement>()

const filtered = computed(() => {
    const needle = query.value.trim().toLowerCase()
    if (!needle) return families.value

    return families.value.filter((family) => family.toLowerCase().includes(needle))
})

async function load() {
    if (families.value.length || loading.value) return
    loading.value = true
    failed.value = false
    try {
        const fonts = await authFetch<string[]>('/api/graphics/fonts')
        families.value = Array.isArray(fonts) ? [...fonts].sort((a, b) => a.localeCompare(b)) : []
    } catch {
        failed.value = true
    } finally {
        loading.value = false
    }
}

function fontStyle(family: string) {
    return { fontFamily: `"${family}", sans-serif` }
}

function toggle() {
    open.value = !open.value
    if (!open.value) return
    void load()
    void nextTick(() => search.value?.focus())
}

function pick(family: string) {
    model.value = family || null
    open.value = false
}

function onOutside(event: PointerEvent) {
    if (open.value && root.value && !root.value.contains(event.target as Node)) open.value = false
}

onMounted(() => document.addEventListener('pointerdown', onOutside))
onBeforeUnmount(() => document.removeEventListener('pointerdown', onOutside))
</script>

<template>
    <div ref="root" class="relative">
        <button
            type="button"
            class="select select-sm w-full text-left font-normal"
            :class="open ? 'border-primary' : ''"
            :title="model ?? t('graphicsText.fontDefault')"
            @click="toggle"
        >
            <span v-if="model" :style="fontStyle(model)">{{ model }}</span>
            <span v-else class="text-base-content/60">{{ t('graphicsText.fontDefault') }}</span>
        </button>
        <div v-if="open" class="absolute z-40 mt-1 w-full rounded-box border border-base-300 bg-base-100 shadow-lg">
            <div class="p-2 border-b border-base-300">
                <input
                    ref="search"
                    v-model="query"
                    type="text"
                    class="input input-sm w-full"
                    :placeholder="t('graphicsText.searchFonts')"
                />
            </div>
            <ul class="max-h-64 overflow-y-auto p-1">
                <li>
                    <button
                        type="button"
                        class="w-full text-left px-2 py-1.5 rounded-sm hover:bg-base-200"
                        :class="{ 'bg-base-200': !model }"
                        @click="pick('')"
                    >
                        {{ t('graphicsText.fontDefault') }}
                    </button>
                </li>
                <li v-if="loading && !families.length" class="px-2 py-1.5 text-sm text-base-content/60">
                    {{ t('graphicsText.loadingFonts') }}
                </li>
                <li v-else-if="failed && !families.length" class="px-2 py-1.5 text-sm text-error">
                    {{ t('graphicsText.loadingFailed') }}
                </li>
                <li v-else-if="!filtered.length" class="px-2 py-1.5 text-sm text-base-content/60">
                    {{ t('graphicsText.noFonts') }}
                </li>
                <li v-for="family in filtered" :key="family">
                    <button
                        type="button"
                        class="w-full text-left px-2 py-1.5 rounded-sm hover:bg-base-200 flex items-center gap-2"
                        :class="{ 'bg-base-200': family === model }"
                        @click="pick(family)"
                    >
                        <span class="text-base leading-6" :style="fontStyle(family)">{{ family }}</span>
                    </button>
                </li>
            </ul>
        </div>
    </div>
</template>
