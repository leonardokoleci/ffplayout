<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'

import { useTransfers } from '@/composables/useTransfers'
import type { TransferSnapshot } from '@/composables/useTransfers'

const { t } = useI18n()
const { transfers, cancelTransfer, dismissTransfer, dismissFinished } = useTransfers()

const hasFinished = computed(() => transfers.value.some((transfer) => transfer.state !== 'running'))

function kindIcon(kind: TransferSnapshot['kind']) {
    if (kind === 'copy') return 'bi-files'
    if (kind === 'move') return 'bi-arrow-right-circle'

    return 'bi-trash'
}

function kindLabel(kind: TransferSnapshot['kind']) {
    if (kind === 'copy') return t('media.transferCopying')
    if (kind === 'move') return t('media.transferMoving')

    return t('media.transferDeleting')
}

function baseName(path: string) {
    return path.replace(/\\/g, '/').split('/').filter(Boolean).slice(-1)[0] || path
}

function fmtBytes(bytes: number) {
    if (bytes >= 1024 * 1024 * 1024) {
        return `${(bytes / 1024 / 1024 / 1024).toFixed(1)} GB`
    }

    if (bytes >= 1024 * 1024) {
        return `${(bytes / 1024 / 1024).toFixed(1)} MB`
    }

    if (bytes >= 1024) {
        return `${(bytes / 1024).toFixed(0)} KB`
    }

    return `${bytes} B`
}

function progress(transfer: TransferSnapshot) {
    if (transfer.state !== 'running') {
        return 100
    }

    if (transfer.total_bytes > 0) {
        return Math.min(100, Math.round((transfer.done_bytes * 100) / transfer.total_bytes))
    }

    if (transfer.total_items > 0) {
        return Math.min(100, Math.round((transfer.done_items * 100) / transfer.total_items))
    }

    return 100
}

function eta(transfer: TransferSnapshot) {
    const { done_bytes, total_bytes, elapsed_seconds } = transfer

    if (done_bytes <= 0 || elapsed_seconds <= 0 || total_bytes <= done_bytes) {
        return ''
    }

    const secondsLeft = Math.round(((total_bytes - done_bytes) * elapsed_seconds) / done_bytes)
    const minutes = Math.floor(secondsLeft / 60)
    const seconds = secondsLeft % 60

    return t('media.transferTimeLeft', {
        time: `${minutes}:${seconds.toString().padStart(2, '0')}`,
    })
}

function detail(transfer: TransferSnapshot) {
    const parts = []

    if (transfer.total_items > 0) {
        parts.push(
            t('media.transferItemsLeft', {
                n: Math.max(0, transfer.total_items - transfer.done_items),
            }),
        )
    }

    if (transfer.total_bytes > 0) {
        parts.push(`${fmtBytes(transfer.done_bytes)} / ${fmtBytes(transfer.total_bytes)}`)
    }

    return parts.join(' • ')
}
</script>
<template>
    <div
        v-if="transfers.length"
        class="fixed bottom-24 right-4 z-30 flex flex-col w-85 max-w-[calc(100vw-2rem)] max-h-[calc(100vh-11rem)] bg-base-100 border border-base-content/20 rounded-box shadow-lg"
    >
        <div
            class="flex items-center gap-2 px-3 py-2 border-b border-base-content/15 shrink-0 rounded-t-box bg-base-100"
        >
            <i class="bi-arrow-repeat text-base-content/60 text-sm" />
            <span class="text-xs font-semibold text-base-content/80">
                {{ t('media.transfers') }} ({{ transfers.length }})
            </span>
            <span class="flex-1" />
            <button
                v-if="hasFinished"
                class="btn btn-ghost btn-xs text-base-content/60 hover:text-base-content"
                @click="dismissFinished"
            >
                <i class="bi-x-lg" />
                {{ t('media.transferDismissAll') }}
            </button>
        </div>

        <div class="flex flex-col overflow-y-auto">
            <div
                v-for="transfer in transfers"
                :key="transfer.id"
                class="px-3 py-2 border-b border-base-content/10 last:border-b-0"
            >
                <div class="flex items-center gap-2">
                    <i class="bi shrink-0" :class="kindIcon(transfer.kind)" />
                    <span class="font-semibold text-sm shrink-0">{{ kindLabel(transfer.kind) }}</span>
                    <span class="text-xs text-base-content/60 truncate flex-1">
                        {{ baseName(transfer.source) }}
                    </span>
                    <button
                        v-if="transfer.state === 'running'"
                        class="btn btn-ghost btn-xs btn-square shrink-0"
                        :title="t('media.transferCancel')"
                        @click="cancelTransfer(transfer.id)"
                    >
                        <i class="bi-x-lg" />
                    </button>
                    <template v-else>
                        <i
                            class="shrink-0"
                            :class="{
                                'bi-check-circle-fill text-success': transfer.state === 'done',
                                'bi-exclamation-circle-fill text-error': transfer.state === 'failed',
                                'bi-slash-circle-fill text-warning': transfer.state === 'cancelled',
                            }"
                        />
                        <button
                            class="btn btn-ghost btn-xs btn-square shrink-0"
                            :title="t('media.transferDismiss')"
                            @click="dismissTransfer(transfer.id)"
                        >
                            <i class="bi-x-lg" />
                        </button>
                    </template>
                </div>

                <progress
                    v-if="transfer.state === 'running'"
                    class="progress progress-primary w-full mt-1.5"
                    :value="progress(transfer)"
                    max="100"
                />

                <div
                    v-if="transfer.state === 'running'"
                    class="flex items-center gap-2 mt-1 text-xs text-base-content/70"
                >
                    <span class="tabular-nums shrink-0">{{ progress(transfer) }}%</span>
                    <span class="truncate flex-1">{{ detail(transfer) }}</span>
                    <span class="shrink-0 tabular-nums">{{ eta(transfer) }}</span>
                </div>

                <div
                    v-if="transfer.state === 'running' && transfer.current_file"
                    class="mt-0.5 text-[11px] text-base-content/50 truncate"
                >
                    <i class="bi-arrow-right-short" />
                    {{ transfer.current_file }}
                </div>

                <div v-if="transfer.state === 'failed'" class="mt-1 text-xs text-error break-words">
                    {{ transfer.message || t('media.transferFailed') }}
                </div>

                <div v-else-if="transfer.state === 'cancelled'" class="mt-1 text-xs text-warning">
                    {{ t('media.transferCancelled') }}
                </div>
            </div>
        </div>
    </div>
</template>
