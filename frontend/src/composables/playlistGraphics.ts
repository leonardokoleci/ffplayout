/** Playlist JSON adapter shared by graphics forms; the backend validates files/decoding. */
export const graphicActions = ['take', 'update', 'stop', 'visibility', 'clear', 'clear_all'] as const
export type GraphicAction = (typeof graphicActions)[number]
export type GraphicRepeat = number | 'forever'
export type GraphicSourceKind = 'browser' | 'animated' | 'image' | 'text'
export type AnimationPreset =
    | 'none'
    | 'fade'
    | 'slide_left'
    | 'slide_right'
    | 'slide_up'
    | 'slide_down'
    | 'slide_fade_left'
    | 'slide_fade_right'
    | 'slide_fade_up'
    | 'slide_fade_down'
    | 'zoom_in'
    | 'zoom_out'
    | 'pulse'
    | 'float'
    | 'sway'
export type AnimationEasing =
    | 'linear'
    | 'ease_in'
    | 'ease_out'
    | 'ease_in_out'
    | 'ease_in_out_sine'
    | 'ease_out_quint'
    | 'smooth'
    | 'ease_out_back'
    | 'ease_out_elastic'
    | 'ease_out_bounce'
export interface GraphicAnimationPart {
    preset: AnimationPreset
    duration: number
    easing?: AnimationEasing
    distance?: number
}
export interface GraphicAnimation {
    in?: GraphicAnimationPart
    continuous?: GraphicAnimationPart
    out?: GraphicAnimationPart
}
const animationPresets: readonly AnimationPreset[] = [
    'none',
    'fade',
    'slide_left',
    'slide_right',
    'slide_up',
    'slide_down',
    'slide_fade_left',
    'slide_fade_right',
    'slide_fade_up',
    'slide_fade_down',
    'zoom_in',
    'zoom_out',
    'pulse',
    'float',
    'sway',
]
const animationEasings: readonly AnimationEasing[] = [
    'linear',
    'ease_in',
    'ease_out',
    'ease_in_out',
    'ease_in_out_sine',
    'ease_out_quint',
    'smooth',
    'ease_out_back',
    'ease_out_elastic',
    'ease_out_bounce',
]
const graphicMovementExtensions = /\.(gif|mov|qt|mp4|m4v|mkv|webm|avi|ts|m2ts|mts)$/i
const graphicVideoExtensions = /\.(mov|qt|mp4|m4v|mkv|webm|avi|ts|m2ts|mts)$/i
const graphicStillImageExtensions = /\.(png|jpe?g|webp|bmp|tiff?|ico)$/i

/** Source path without query/fragment suffixes. */
export function graphicSourcePath(source?: string): string {
    return (source ?? '').trim().split(/[?#]/, 1)[0]
}

/** Match the playout backend: http(s) URLs and .html/.htm files render in a browser. */
export function graphicSourceIsHtml(source?: string): boolean {
    const path = graphicSourcePath(source)
    return /^https?:\/\//i.test(path) || /\.html?$/i.test(path)
}

/** Native text layers use the `text://` marker in the source field. */
export function graphicSourceIsText(source?: string): boolean {
    return /^text:\/\//i.test(graphicSourcePath(source))
}

/** A source shown as a video in browser previews; GIFs stay in an image element. */
export function graphicSourceIsVideo(source?: string): boolean {
    return !graphicSourceIsHtml(source) && graphicVideoExtensions.test(graphicSourcePath(source))
}

/** Classify a source for type-specific editor controls. */
export function graphicSourceKind(source?: string, sourceDuration?: number | null): GraphicSourceKind {
    const path = graphicSourcePath(source)
    if (graphicSourceIsText(source)) return 'text'
    if (graphicSourceIsHtml(source)) return 'browser'
    if (graphicMovementExtensions.test(path)) return 'animated'
    if (graphicStillImageExtensions.test(path)) return 'image'
    return /\.avif$/i.test(path) && sourceDuration != null && sourceDuration > 0 ? 'animated' : 'image'
}

export interface GraphicTextBackground {
    color: string
    opacity: number
    padding: number
}

export interface GraphicTextScroll {
    direction: 'none' | 'left_to_right' | 'right_to_left' | 'up' | 'down'
    speed: number
    repeat: number
}

export interface GraphicTextSettings {
    text: string
    font_family?: string | null
    font_weight?: 'normal' | 'semibold' | 'bold' | null
    font_size: number
    line_spacing: number
    text_color: string
    text_opacity: number
    background?: GraphicTextBackground | null
    scroll?: GraphicTextScroll | null
    use_filename?: boolean
    filename_regex?: string | null
}

export const graphicScaleFilters = ['fast', 'bilinear', 'bicubic', 'lanczos', 'nearest'] as const

export type GraphicScaleFilter = (typeof graphicScaleFilters)[number]

export interface GraphicEvent {
    [key: string]: unknown
    at: number
    action: GraphicAction
    layer?: number
    source?: string
    text?: GraphicTextSettings
    /** Legacy switch kept for older definitions; an explicit scale_filter wins. */
    high_quality?: boolean
    scale_filter?: GraphicScaleFilter
    html_fps?: number
    capture_interval_ms?: number
    size?: [number, number] | null
    crop?: [number, number, number, number] | null
    position?: [number, number] | null
    opacity?: number | null
    z_index?: number | null
    fade_in?: number
    hold?: number | null
    duration?: number | null
    fade_out?: number
    source_repeat?: GraphicRepeat
    source_end?: 'hide' | 'hold_last'
    animation?: GraphicAnimation
    visible?: boolean
}

/** Unknown fields survive editing; unsupported shapes remain untouched in the parent. */
export function readGraphicEvents(value: unknown): GraphicEvent[] | undefined {
    if (value == null) return []
    if (!Array.isArray(value)) return undefined
    const numeric = ['layer', 'opacity', 'z_index', 'fade_in', 'hold', 'duration', 'fade_out']
    for (const item of value) {
        if (
            !item ||
            typeof item !== 'object' ||
            Array.isArray(item) ||
            typeof item.at !== 'number' ||
            !graphicActions.includes(item.action)
        )
            return undefined
        if (numeric.some((key) => item[key] != null && typeof item[key] !== 'number')) return undefined
        if (
            ['size', 'position'].some(
                (key) =>
                    item[key] != null &&
                    (!Array.isArray(item[key]) ||
                        item[key].length !== 2 ||
                        item[key].some((part: unknown) => typeof part !== 'number')),
            )
        )
            return undefined
        if (
            item.crop != null &&
            (!Array.isArray(item.crop) ||
                item.crop.length !== 4 ||
                item.crop.some((part: unknown) => typeof part !== 'number'))
        )
            return undefined
        if (
            item.action === 'take' &&
            ['position', 'opacity', 'z_index', 'fade_in', 'fade_out'].some((key) => item[key] === null)
        )
            return undefined
        if (item.high_quality !== undefined && typeof item.high_quality !== 'boolean') return undefined
        if (
            item.scale_filter !== undefined &&
            !graphicScaleFilters.includes(item.scale_filter as GraphicScaleFilter)
        )
            return undefined
        if (item.html_fps !== undefined && !integer(item.html_fps, 1, 120)) return undefined
        if (item.capture_interval_ms !== undefined && !integer(item.capture_interval_ms, 16, 1000)) return undefined
        if (item.source != null && typeof item.source !== 'string') return undefined
        if (item.visible != null && typeof item.visible !== 'boolean') return undefined
        if (
            item.source_repeat !== undefined &&
            typeof item.source_repeat !== 'number' &&
            item.source_repeat !== 'forever'
        )
            return undefined
        if (item.source_end !== undefined && !['hide', 'hold_last'].includes(item.source_end)) return undefined
    }
    return value as GraphicEvent[]
}

/** Clamp a crop rectangle to a source while keeping its size even and inside the source. */
export function clampGraphicCrop(
    crop: readonly [number, number, number, number],
    source: readonly [number, number],
): [number, number, number, number] {
    const maxWidth = Math.max(2, Math.min(8192, Math.floor(source[0] / 2) * 2))
    const maxHeight = Math.max(2, Math.min(8192, Math.floor(source[1] / 2) * 2))
    const width = Math.min(maxWidth, Math.max(2, Math.round(crop[2] / 2) * 2))
    const height = Math.min(maxHeight, Math.max(2, Math.round(crop[3] / 2) * 2))
    const x = Math.max(0, Math.min(Math.round(crop[0]), source[0] - width))
    const y = Math.max(0, Math.min(Math.round(crop[1]), source[1] - height))

    return [x, y, width, height]
}

/** The largest even crop rectangle that covers a source. */
export function fullGraphicCrop(source: readonly [number, number]): [number, number, number, number] {
    const width = Math.max(2, Math.min(8192, Math.floor(source[0] / 2) * 2))
    const height = Math.max(2, Math.min(8192, Math.floor(source[1] / 2) * 2))

    return [0, 0, width, height]
}

/** Grow an HTML viewport just enough to contain a resized visible region. */
export function grownHtmlViewport(
    crop: readonly [number, number, number, number],
    viewport: readonly [number, number],
): [number, number] {
    return [0, 1].map((axis) => {
        const needed = Math.ceil((crop[axis] + crop[axis + 2]) / 2) * 2
        return Math.min(8192, Math.max(viewport[axis], Math.max(2, needed)))
    }) as [number, number]
}

/** Resize the rendered HTML viewport so the visible crop region becomes the requested size. */
export function htmlLayoutFromSize(
    crop: readonly [number, number, number, number],
    viewport: readonly [number, number],
    placed: readonly [number, number],
): { size: [number, number]; crop: [number, number, number, number] } {
    const scale: [number, number] = [placed[0] / crop[2], placed[1] / crop[3]]
    const size = [0, 1].map((axis) => {
        const value = viewport[axis] * scale[axis]
        return Number.isFinite(value) ? Math.min(8192, Math.max(2, Math.round(value / 2) * 2)) : viewport[axis]
    }) as [number, number]
    const desired: [number, number, number, number] = [
        Math.round(crop[0] * scale[0]),
        Math.round(crop[1] * scale[1]),
        Math.round(crop[2] * scale[0]),
        Math.round(crop[3] * scale[1]),
    ]

    return { size, crop: clampGraphicCrop(desired, size) }
}

function evenDimension(value: number, maximum: number): number {
    return Math.max(2, Math.min(maximum, Math.round(value / 2) * 2))
}

function aspectDimensions(
    width: number,
    height: number,
    ratio: number,
    source: readonly [number, number],
): [number, number] {
    const maxWidth = Math.max(2, Math.floor(Math.min(8192, source[0]) / 2) * 2)
    const maxHeight = Math.max(2, Math.floor(Math.min(8192, source[1]) / 2) * 2)
    const area = Math.max(4, width * height)
    let nextWidth = Math.sqrt(area * ratio)
    let nextHeight = nextWidth / ratio
    if (nextWidth > maxWidth) {
        nextWidth = maxWidth
        nextHeight = nextWidth / ratio
    }
    if (nextHeight > maxHeight) {
        nextHeight = maxHeight
        nextWidth = nextHeight * ratio
    }
    nextWidth = evenDimension(nextWidth, maxWidth)
    nextHeight = evenDimension(nextWidth / ratio, maxHeight)
    if (nextHeight > maxHeight) {
        nextHeight = maxHeight
        nextWidth = evenDimension(nextHeight * ratio, maxWidth)
    }

    return [nextWidth, nextHeight]
}

/** Reshape a crop to an aspect ratio while keeping its centre and approximate area. */
export function cropForAspect(
    crop: readonly [number, number, number, number],
    aspect: readonly [number, number],
    source: readonly [number, number],
): [number, number, number, number] {
    const clamped = clampGraphicCrop(crop, source)
    const ratio = aspect[0] / aspect[1]
    if (!Number.isFinite(ratio) || ratio <= 0) return clamped
    const [width, height] = aspectDimensions(clamped[2], clamped[3], ratio, source)
    const centerX = clamped[0] + clamped[2] / 2
    const centerY = clamped[1] + clamped[3] / 2

    return clampGraphicCrop([Math.round(centerX - width / 2), Math.round(centerY - height / 2), width, height], source)
}

function shapedCropFromHandle(
    next: readonly [number, number, number, number],
    aspect: readonly [number, number],
    source: readonly [number, number],
    mode: Exclude<GraphicCropHandle, 'move'>,
): [number, number, number, number] {
    const ratio = aspect[0] / aspect[1]
    if (!Number.isFinite(ratio) || ratio <= 0) return clampGraphicCrop(next, source)
    const [width, height] = aspectDimensions(Math.max(2, next[2]), Math.max(2, next[3]), ratio, source)
    const left = next[0]
    const top = next[1]
    const right = next[0] + next[2]
    const bottom = next[1] + next[3]
    const centerX = (left + right) / 2
    const centerY = (top + bottom) / 2
    let x = left
    let y = top
    switch (mode) {
        case 'resize-tl':
            x = right - width
            y = bottom - height
            break
        case 'resize-t':
            x = centerX - width / 2
            y = bottom - height
            break
        case 'resize-tr':
            x = left
            y = bottom - height
            break
        case 'resize-r':
            x = left
            y = centerY - height / 2
            break
        case 'resize-br':
            x = left
            y = top
            break
        case 'resize-b':
            x = centerX - width / 2
            y = top
            break
        case 'resize-bl':
            x = right - width
            y = top
            break
        case 'resize-l':
            x = right - width
            y = centerY - height / 2
            break
    }

    return clampGraphicCrop([Math.round(x), Math.round(y), width, height], source)
}

export function graphicCropDragScale(
    crop: readonly [number, number, number, number],
    placed: readonly [number, number],
): [number, number] {
    return [0, 1].map((axis) => {
        const value = crop[axis + 2] / placed[axis]
        return Number.isFinite(value) && value > 0 ? value : 1
    }) as [number, number]
}

export type GraphicCropHandle =
    'move' | 'resize-tl' | 'resize-t' | 'resize-tr' | 'resize-r' | 'resize-br' | 'resize-b' | 'resize-bl' | 'resize-l'

export function graphicCropFromHandle(
    crop: readonly [number, number, number, number],
    delta: readonly [number, number],
    scale: readonly [number, number],
    source: readonly [number, number],
    mode: GraphicCropHandle,
    aspect?: readonly [number, number],
): [number, number, number, number] {
    if (![...crop, ...delta, ...scale, ...source].every(Number.isFinite)) return [...crop]

    const dx = delta[0] * scale[0]
    const dy = delta[1] * scale[1]
    const next: [number, number, number, number] = [...crop]
    switch (mode) {
        case 'move':
            next[0] += dx
            next[1] += dy
            break
        case 'resize-tl':
            next[0] += dx
            next[1] += dy
            next[2] -= dx
            next[3] -= dy
            break
        case 'resize-t':
            next[1] += dy
            next[3] -= dy
            break
        case 'resize-tr':
            next[1] += dy
            next[2] += dx
            next[3] -= dy
            break
        case 'resize-r':
            next[2] += dx
            break
        case 'resize-br':
            next[2] += dx
            next[3] += dy
            break
        case 'resize-b':
            next[3] += dy
            break
        case 'resize-bl':
            next[0] += dx
            next[2] -= dx
            next[3] += dy
            break
        case 'resize-l':
            next[0] += dx
            next[2] -= dx
            break
    }

    if (aspect && mode !== 'move') return shapedCropFromHandle(next, aspect, source, mode)

    return clampGraphicCrop(next, source)
}

export function clampHtmlCrop(
    crop: readonly [number, number, number, number],
    viewport: readonly [number, number],
): [number, number, number, number] {
    return clampGraphicCrop(crop, viewport)
}

export function defaultTextSettings(): GraphicTextSettings {
    return {
        text: '',
        font_family: null,
        font_weight: 'normal',
        font_size: 24,
        line_spacing: 4,
        text_color: '#ffffff',
        text_opacity: 1,
        background: null,
        scroll: null,
    }
}

export function newTextGraphicEvent(at = 0, layer = 1): GraphicEvent {
    return {
        at,
        action: 'take',
        layer,
        source: 'text://',
        scale_filter: 'bilinear',
        text: defaultTextSettings(),
    }
}

export function newGraphicEvent(action: GraphicAction, at = 0, layer = 1): GraphicEvent {
    if (action === 'clear_all') return { at, action }
    if (action === 'take')
        return {
            at,
            action,
            layer,
            source: '',
            scale_filter: 'bilinear',
            html_fps: 60,
            capture_interval_ms: 100,
            position: [0, 0],
            opacity: 1,
            z_index: 0,
            fade_in: 0,
            fade_out: 0,
            source_repeat: 'forever',
            source_end: 'hide',
        }
    if (action === 'visibility') return { at, action, layer, visible: true }
    return { at, action, layer }
}

export interface GraphicIssue {
    index: number
    code: string
}
const finite = (value: unknown): value is number => typeof value === 'number' && Number.isFinite(value)
const integer = (value: unknown, min: number, max: number) =>
    finite(value) && Number.isInteger(value) && value >= min && value <= max
const time = (value: unknown) => finite(value) && value >= 0 && value < Number.MAX_SAFE_INTEGER / 1_000_000
const validSourceRepeat = (value: unknown) => value === 'forever' || integer(value, 1, 0xffff_ffff)
const validAnimation = (value: unknown) => {
    if (value == null) return true
    if (!value || typeof value !== 'object') return false
    return ['in', 'continuous', 'out'].every((phase) => {
        const part = (value as Record<string, unknown>)[phase]
        if (part == null) return true
        if (!part || typeof part !== 'object') return false
        const item = part as Record<string, unknown>
        return (
            animationPresets.includes(item.preset as AnimationPreset) &&
            finite(item.duration) &&
            item.duration >= 0 &&
            (item.easing == null || animationEasings.includes(item.easing as AnimationEasing)) &&
            (item.distance == null || finite(item.distance))
        )
    })
}
const micros = (value: number) => Math.round(value * 1_000_000)

interface ActiveLayer {
    start: number
    end: number
    entrance: number
    exit: number
    active?: number
    stopped: boolean
}

export function validateGraphicEvents(events: GraphicEvent[], clipDuration = Infinity): GraphicIssue[] {
    const issues: GraphicIssue[] = []
    const active = new Map<number, ActiveLayer>()
    let previous = 0
    const clipEnd = micros(clipDuration)
    const add = (index: number, code: string) => issues.push({ index, code })
    if (events.length > 256) add(-1, 'eventLimit')
    events.forEach((event, index) => {
        if (!time(event.at)) {
            add(index, 'time')
            return
        }
        const at = micros(event.at)
        if (at < previous) add(index, 'order')
        previous = at
        for (const [id, layer] of active) if (layer.end <= at) active.delete(id)
        if (event.action === 'clear_all') {
            if (at < clipEnd) active.clear()
            return
        }
        if (!integer(event.layer, 0, Number.MAX_SAFE_INTEGER)) {
            add(index, 'layer')
            return
        }
        const structuralStart = issues.length
        if (event.position != null && !event.position.every((v) => integer(v, -0x8000_0000, 0x7fff_ffff)))
            add(index, 'position')
        if (event.opacity != null && !finite(event.opacity)) add(index, 'opacity')
        if (event.z_index != null && !integer(event.z_index, -0x8000_0000, 0x7fff_ffff)) add(index, 'position')
        // Serde parses every event before the backend skips times past the clip
        // end. Keep wire-type/range checks here, but defer playback semantics.
        if (event.action === 'visibility' && typeof event.visible !== 'boolean') add(index, 'visible')
        if (event.action === 'take') {
            if (typeof event.source !== 'string') add(index, 'source')
            if (event.html_fps != null && !integer(event.html_fps, 1, 120)) add(index, 'htmlFps')
            if (event.capture_interval_ms != null && !integer(event.capture_interval_ms, 16, 1000))
                add(index, 'captureInterval')
            if (event.size != null && !event.size.every((v) => integer(v, 0, 0xffff_ffff))) add(index, 'size')
            if (event.crop != null && !event.crop.every((v) => integer(v, 0, 0xffff_ffff))) add(index, 'crop')
            if (![event.fade_in ?? 0, event.fade_out ?? 0, event.hold ?? 0, event.duration ?? 0].every(finite))
                add(index, 'time')
            if (!validSourceRepeat(event.source_repeat ?? 'forever')) add(index, 'repeat')
            if (!validAnimation(event.animation)) add(index, 'animation')
            // A text layer may have empty content: rules and use-filename
            // layers fill the text at runtime.
            if (graphicSourceIsText(event.source) && !event.text) add(index, 'text')
        }
        if (issues.length > structuralStart || at >= clipEnd) return
        if (event.opacity != null && (event.opacity < 0 || event.opacity > 1)) add(index, 'opacity')
        if (event.action === 'take') {
            if (
                !event.source!.trim() ||
                (event.source!.includes('://') &&
                    !/^https?:\/\//i.test(event.source!) &&
                    !/^text:\/\//i.test(event.source!))
            )
                add(index, 'source')
            if (event.size != null && !event.size.every((v) => integer(v, 2, 8192) && v % 2 === 0)) add(index, 'size')
            if (event.crop != null && ![event.crop[2], event.crop[3]].every((v) => integer(v, 2, 8192) && v % 2 === 0))
                add(index, 'crop')
            if (
                ![event.fade_in ?? 0, event.fade_out ?? 0].every(time) ||
                (event.hold != null && !time(event.hold)) ||
                (event.duration != null && !time(event.duration))
            ) {
                add(index, 'time')
                return
            }
            if (event.duration != null && event.hold != null) add(index, 'duration')
            let entrance = micros(event.fade_in ?? 0)
            let exit = micros(event.fade_out ?? 0)
            const requestedDuration =
                event.duration != null
                    ? micros(event.duration)
                    : event.hold != null
                      ? entrance + micros(event.hold) + exit
                      : Number.isFinite(clipEnd)
                        ? clipEnd - at
                        : undefined
            const finiteDuration =
                requestedDuration === undefined ? undefined : Math.min(requestedDuration, clipEnd - at)
            const duration = finiteDuration ?? 0
            if (finiteDuration !== undefined && entrance + exit > duration) {
                entrance = Math.floor((duration * entrance) / (entrance + exit))
                exit = duration - entrance
            }
            if (active.has(event.layer!)) add(index, 'activeLayer')
            const end = finiteDuration === undefined ? Infinity : at + duration
            active.set(event.layer!, {
                start: at,
                end,
                entrance,
                exit,
                active: finiteDuration,
                stopped: false,
            })
            // Keep in sync with ff_graphics Limits.layers (crates/graphics/src/scene/playlist.rs).
            if (active.size > 256) add(index, 'layerLimit')
            return
        }
        const layer = active.get(event.layer!)
        if (!layer) {
            add(index, 'unknownLayer')
            return
        }
        if (event.action === 'clear') active.delete(event.layer!)
        if (event.action === 'stop' && !layer.stopped) {
            const elapsed = at - layer.start
            const phase = elapsed
            const transparent =
                (layer.entrance > 0 && phase === 0) || (layer.active !== undefined && phase >= layer.active)
            layer.end =
                at +
                (transparent
                    ? 0
                    : Math.min(
                          layer.exit,
                          layer.end - at,
                          layer.active === undefined ? Infinity : layer.active - phase,
                      ))
            layer.stopped = true
        }
    })
    return issues
}
