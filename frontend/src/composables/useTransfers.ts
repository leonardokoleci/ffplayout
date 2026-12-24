import { ref } from 'vue'

import { authFetch } from '@/composables/authFetch'
import { useAuth } from '@/stores/auth'
import { useConfig } from '@/stores/config'

export interface TransferSnapshot {
    id: string
    kind: 'copy' | 'move' | 'delete'
    source: string
    target: string | null
    state: 'running' | 'done' | 'failed' | 'cancelled'
    recursive: boolean
    total_bytes: number
    done_bytes: number
    total_items: number
    done_items: number
    current_file: string
    elapsed_seconds: number
    message: string
}

// Module-level state: transfers keep running on the server, so the panel
// survives view switches and page reloads restore it from the API.
const transfers = ref<TransferSnapshot[]>([])
let pollTimer: ReturnType<typeof setInterval> | null = null

// When a job started.
const POLL_INTERVAL = 700

// How long a finished job stays visible in the panel before it is dropped.
// Finished jobs never come back from the server list, so nothing lingers
// across page refreshes.
const FINISHED_LIFETIME = 6000

const finishedAt = new Map<string, number>()

function channelId() {
    const configStore = useConfig()

    return configStore.channels[configStore.i]?.id
}

async function fetchAll() {
    const authStore = useAuth()
    const id = channelId()

    if (!id) {
        return
    }

    try {
        const list = await authFetch<TransferSnapshot[]>(`/api/file/${id}/transfers`, {
            headers: { ...authStore.authHeader },
        })

        if (!Array.isArray(list)) {
            return
        }

        const runningIds = new Set(list.map((transfer) => transfer.id))

        // Jobs that left the running list need their final state; the
        // server keeps finished snapshots for a while.
        const resolved: TransferSnapshot[] = []

        for (const tracked of transfers.value.filter(
            (transfer) => transfer.state === 'running' && !runningIds.has(transfer.id),
        )) {
            try {
                const snapshot = await authFetch<TransferSnapshot>(`/api/file/${id}/transfer/${tracked.id}`, {
                    headers: { ...authStore.authHeader },
                })

                resolved.push(snapshot)
            } catch {
                resolved.push({ ...tracked, state: 'done' })
            }
        }

        const finishedIds = new Set(resolved.map((transfer) => transfer.id))
        const finishedLocal = transfers.value.filter(
            (transfer) =>
                transfer.state !== 'running' &&
                !runningIds.has(transfer.id) &&
                !finishedIds.has(transfer.id),
        )

        transfers.value = [...list, ...resolved, ...finishedLocal]
    } catch {
        // Keep the last known state; the next tick retries.
    }
}

// Remove finished entries once their feedback window has passed.
function cleanupFinished() {
    const now = Date.now()

    transfers.value = transfers.value.filter((transfer) => {
        if (transfer.state === 'running') {
            finishedAt.delete(transfer.id)

            return true
        }

        if (!finishedAt.has(transfer.id)) {
            finishedAt.set(transfer.id, now)

            return true
        }

        const expired = now - finishedAt.get(transfer.id)! >= FINISHED_LIFETIME

        if (expired) {
            finishedAt.delete(transfer.id)
        }

        return !expired
    })
}

function ensurePolling() {
    if (pollTimer) {
        return
    }

    pollTimer = setInterval(async () => {
        // Fetch first, then clean up, and only stop when nothing is left
        // afterwards — otherwise aged entries could never be removed.
        if (transfers.value.some((transfer) => transfer.state === 'running')) {
            await fetchAll()
        }

        cleanupFinished()

        const hasRunning = transfers.value.some((transfer) => transfer.state === 'running')
        const hasPendingFinished = transfers.value.some((transfer) => {
            const at = finishedAt.get(transfer.id)

            return transfer.state !== 'running' && (at === undefined || Date.now() - at < FINISHED_LIFETIME)
        })

        if (!hasRunning && !hasPendingFinished && pollTimer) {
            clearInterval(pollTimer)
            pollTimer = null
        }
    }, POLL_INTERVAL)
}

export function useTransfers() {
    // Start a background copy/move/delete and track it in the panel.
    async function startTransfer(
        kind: 'copy' | 'move' | 'delete',
        source: string,
        target?: string,
        recursive = false,
    ): Promise<TransferSnapshot> {
        const authStore = useAuth()
        const configStore = useConfig()
        const id = channelId()

        const job = await authFetch<TransferSnapshot>(`/api/file/${id}/transfer`, {
            method: 'POST',
            headers: { ...configStore.contentType, ...authStore.authHeader },
            body: JSON.stringify({ kind, source, target, recursive }),
        })

        transfers.value = [...transfers.value, job]
        ensurePolling()

        return job
    }

    function cancelTransfer(jobId: string) {
        const authStore = useAuth()
        const id = channelId()

        authFetch<void>(`/api/file/${id}/transfer/${jobId}/cancel`, {
            method: 'POST',
            headers: { ...authStore.authHeader },
        }).catch(() => {})
    }

    // Remove one finished entry from the panel.
    function dismissTransfer(jobId: string) {
        transfers.value = transfers.value.filter((transfer) => transfer.id !== jobId)
        finishedAt.delete(jobId)
    }

    // Remove all finished entries; running jobs stay tracked.
    function dismissFinished() {
        transfers.value = transfers.value.filter((transfer) => {
            const keep = transfer.state === 'running'

            if (!keep) {
                finishedAt.delete(transfer.id)
            }

            return keep
        })
    }

    return {
        transfers,
        startTransfer,
        cancelTransfer,
        dismissTransfer,
        dismissFinished,
        refreshTransfers: fetchAll,
    }
}
