const PREFIX = '[ffplayout preview]'
const STATE_PREFIX = '[FFPREVIEW]'

export function previewLog(event: string, details: Record<string, unknown> = {}) {
    console.info(`${PREFIX} ${new Date().toISOString()} ${event}`, details)
}

export function previewStateLog(event: string, details: Record<string, unknown> = {}) {
    console.info(`${STATE_PREFIX} ${new Date().toISOString()} ${event}`, details)
}

export function previewStateTrace() {
    return new Error().stack?.split('\n').slice(2, 5).map((line) => line.trim()).join(' | ') ?? ''
}

export function previewNumber(value: number) {
    return Number.isFinite(value) ? Math.round(value * 1000) / 1000 : null
}
