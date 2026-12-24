import { previewStateLog, previewStateTrace } from './previewDebug'

const PAUSED_KEY = 'ffplayout_preview_paused'
const MUTED_KEY = 'ffplayout_preview_muted'
const VOLUME_KEY = 'ffplayout_preview_volume'
// Volume was stored under this key before the preview state was persisted.
const LEGACY_VOLUME_KEY = 'volume'

export interface PreviewStoredState {
    paused: boolean | null
    muted: boolean | null
    volume: number | null
}

function readBool(key: string): boolean | null {
    const raw = localStorage.getItem(key)
    return raw === null ? null : raw === '1'
}

export function readPreviewState(): PreviewStoredState {
    const raw = {
        paused: localStorage.getItem(PAUSED_KEY),
        muted: localStorage.getItem(MUTED_KEY),
        volume: localStorage.getItem(VOLUME_KEY),
        legacyVolume: localStorage.getItem(LEGACY_VOLUME_KEY),
    }
    const volumeRaw = raw.volume ?? raw.legacyVolume
    const volume = volumeRaw === null ? null : Number(volumeRaw)

    const state = {
        paused: readBool(PAUSED_KEY),
        muted: readBool(MUTED_KEY),
        volume: volume !== null && Number.isFinite(volume) ? Math.min(1, Math.max(0, volume)) : null,
    }
    if (import.meta.env.DEV) {
        previewStateLog(
            `storage-read P=${String(raw.paused)} M=${String(raw.muted)} V=${String(raw.volume)} legacyV=${String(raw.legacyVolume)}`,
            { raw, state },
        )
    }
    return state
}

export function savePreviewState(patch: Partial<PreviewStoredState>) {
    if (patch.paused != null) localStorage.setItem(PAUSED_KEY, patch.paused ? '1' : '0')
    if (patch.muted != null) localStorage.setItem(MUTED_KEY, patch.muted ? '1' : '0')
    if (patch.volume != null) localStorage.setItem(VOLUME_KEY, String(patch.volume))
    if (import.meta.env.DEV) {
        previewStateLog(
            `storage-write P=${String(patch.paused)} M=${String(patch.muted)} V=${String(patch.volume)}`,
            {
                patch,
                raw: {
                    paused: localStorage.getItem(PAUSED_KEY),
                    muted: localStorage.getItem(MUTED_KEY),
                    volume: localStorage.getItem(VOLUME_KEY),
                },
                trace: previewStateTrace(),
            },
        )
    }
}
