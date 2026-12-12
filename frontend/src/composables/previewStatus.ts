/** A playout status sample paired with the local time it reached the browser. */
export interface TimedPlayoutStatus {
    receivedAt: number
    status: Pick<PlayoutStatus, 'elapsed' | 'media'>
}

/**
 * Reconstruct current playout position from backend status samples.
 *
 * The backend reports actual rendered playout position (not wall-clock schedule).
 * Between SSE samples we advance elapsed by local receive time so countdown/progress
 * stays smooth while remaining backend-authoritative at each update.
 */
export function playoutStatusAt(history: readonly TimedPlayoutStatus[], at: number) {
    if (history.length === 0) return undefined

    let selected = history[0]
    for (const entry of history) {
        if (entry.receivedAt > at) break
        selected = entry
    }

    const { media } = selected.status
    const duration = Math.max(0, media.out - media.in)
    const elapsed = Math.min(duration, Math.max(0, selected.status.elapsed + (at - selected.receivedAt) / 1000))

    return {
        media,
        elapsed,
        progress: duration > 0 ? (elapsed / duration) * 100 : 0,
    }
}
