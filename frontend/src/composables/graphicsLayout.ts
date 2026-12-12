/** Map a browser drag to even program pixels, including off-canvas placement. */
export function graphicDragPosition(
    origin: readonly [number, number],
    delta: readonly [number, number],
    canvas: readonly [number, number],
    preview: readonly [number, number],
): [number, number] {
    return [0, 1].map((axis) => {
        if (!Number.isFinite(preview[axis]) || preview[axis] <= 0) return origin[axis]
        const pixels = origin[axis] + (delta[axis] * canvas[axis]) / preview[axis]
        return Number.isFinite(pixels)
            ? Math.max(-2147483648, Math.min(2147483646, Math.round(pixels / 2) * 2))
            : origin[axis]
    }) as [number, number]
}

/** Project a corner drag onto program pixels; free-stretch by default or lock onto the source aspect ratio. */
export function graphicResizeSize(
    origin: readonly [number, number],
    delta: readonly [number, number],
    canvas: readonly [number, number],
    preview: readonly [number, number],
    source: readonly [number, number] = origin,
    lock = false,
): [number, number] {
    if (
        ![...origin, ...canvas, ...preview, ...source].every((value) => Number.isFinite(value) && value > 0) ||
        !delta.every(Number.isFinite)
    )
        return [...origin]
    if (!lock) {
        return [0, 1].map((axis) => {
            const value = origin[axis] + (delta[axis] * canvas[axis]) / preview[axis]
            return Math.max(2, Math.min(8192, Math.round(value / 2) * 2))
        }) as [number, number]
    }
    const width = origin[0] + (delta[0] * canvas[0]) / preview[0]
    const height = origin[1] + (delta[1] * canvas[1]) / preview[1]
    const projected = (width * source[0] + height * source[1]) / (source[0] ** 2 + source[1] ** 2)
    if (!Number.isFinite(projected)) return [...origin]
    const minimum = Math.max(2 / source[0], 2 / source[1])
    const maximum = Math.min(8192 / source[0], 8192 / source[1])
    const scale = Math.min(maximum, Math.max(minimum, projected))
    return source.map((value) => Math.max(2, Math.min(8192, Math.round((value * scale) / 2) * 2))) as [number, number]
}

export type GraphicResizeHandle = 'tl' | 't' | 'tr' | 'r' | 'br' | 'b' | 'bl' | 'l'

export function graphicResizeFromHandle(
    position: readonly [number, number],
    origin: readonly [number, number],
    delta: readonly [number, number],
    canvas: readonly [number, number],
    preview: readonly [number, number],
    source: readonly [number, number],
    handle: GraphicResizeHandle,
    lock = false,
): { position: [number, number]; size: [number, number] } {
    const direction: [number, number] = [
        handle.includes('l') ? -delta[0] : handle.includes('r') ? delta[0] : 0,
        handle.includes('t') ? -delta[1] : handle.includes('b') ? delta[1] : 0,
    ]
    const size = graphicResizeSize(origin, direction, canvas, preview, source, lock && handle.length === 2)
    return {
        position: [
            handle.includes('l') ? position[0] + origin[0] - size[0] : position[0],
            handle.includes('t') ? position[1] + origin[1] - size[1] : position[1],
        ],
        size,
    }
}

export function graphicResizeFromCorner(
    position: readonly [number, number],
    origin: readonly [number, number],
    delta: readonly [number, number],
    canvas: readonly [number, number],
    preview: readonly [number, number],
    source: readonly [number, number],
    fromStart = false,
    lock = false,
): { position: [number, number]; size: [number, number] } {
    return graphicResizeFromHandle(position, origin, delta, canvas, preview, source, fromStart ? 'tl' : 'br', lock)
}

/** Fit oversized graphics into the program canvas while respecting YUVA size limits. */
export function graphicFitSize(source: readonly [number, number], canvas: readonly [number, number]): [number, number] {
    if (![...source, ...canvas].every((value) => Number.isFinite(value) && value > 0)) return [2, 2]
    const scale = Math.min(canvas[0] / source[0], canvas[1] / source[1], 8192 / source[0], 8192 / source[1])
    return source.map((value) => Math.max(2, Math.floor((value * scale) / 2) * 2)) as [number, number]
}

export type GraphicAlignmentRect = {
    position: [number, number]
    size: [number, number]
}

export type GraphicAlignmentGuide = {
    axis: 0 | 1
    position: number
}

export type GraphicCrop = [number, number, number, number]

export type GraphicLayoutSnapshot = {
    position: [number, number]
    size?: [number, number]
    crop?: GraphicCrop | null
}

export type GraphicLayoutPatch = {
    position?: [number, number]
    size?: [number, number]
    crop?: GraphicCrop | null
}

const GRAPHIC_SNAP_THRESHOLD_PX = 6

function graphicProgramPixel(value: number): number {
    return Math.max(-2147483648, Math.min(2147483646, Math.round(value / 2) * 2))
}

export function graphicLayoutSnapshot(
    position: readonly [number, number],
    size?: readonly [number, number] | null,
    crop?: readonly [number, number, number, number] | null,
): GraphicLayoutSnapshot {
    return {
        position: [position[0], position[1]],
        ...(size ? { size: [size[0], size[1]] } : {}),
        ...(crop ? { crop: [crop[0], crop[1], crop[2], crop[3]] } : {}),
    }
}

export function graphicRestorePatch(
    snapshot: GraphicLayoutSnapshot,
    currentCrop?: readonly [number, number, number, number] | null,
): GraphicLayoutPatch {
    const patch: GraphicLayoutPatch = { position: [snapshot.position[0], snapshot.position[1]] }
    if (snapshot.size) patch.size = [snapshot.size[0], snapshot.size[1]]
    if (snapshot.crop) patch.crop = [snapshot.crop[0], snapshot.crop[1], snapshot.crop[2], snapshot.crop[3]]
    else if (currentCrop != null) patch.crop = null
    return patch
}

function graphicAlignmentTargets(
    axis: 0 | 1,
    canvas: readonly [number, number],
    peers: readonly GraphicAlignmentRect[],
): number[] {
    const targets: number[] = []
    const addTarget = (target: number) => {
        if (Number.isFinite(target) && !targets.some((value) => Math.abs(value - target) < 0.001)) targets.push(target)
    }
    addTarget(canvas[axis] / 2)
    addTarget(0)
    addTarget(canvas[axis])
    for (const peer of peers) {
        if (!Number.isFinite(peer.position[axis]) || !Number.isFinite(peer.size[axis]) || peer.size[axis] <= 0) continue
        addTarget(peer.position[axis])
        addTarget(peer.position[axis] + peer.size[axis] / 2)
        addTarget(peer.position[axis] + peer.size[axis])
    }
    return targets
}

/** Snap graphic edges, centers and peer edges within six preview pixels, independently on each axis. */
export function graphicSnapPosition(
    position: readonly [number, number],
    size: readonly [number, number],
    canvas: readonly [number, number],
    preview: readonly [number, number],
    peers: readonly GraphicAlignmentRect[] = [],
): { position: [number, number]; guides: GraphicAlignmentGuide[] } {
    const result: [number, number] = [position[0], position[1]]
    const guides: GraphicAlignmentGuide[] = []
    for (const axis of [0, 1] as const) {
        if (
            ![size[axis], canvas[axis], preview[axis]].every((value) => Number.isFinite(value) && value > 0) ||
            !Number.isFinite(position[axis])
        )
            continue
        const scale = preview[axis] / canvas[axis]
        if (!Number.isFinite(scale) || scale <= 0) continue
        const anchors = [0, size[axis] / 2, size[axis]]
        const targets = graphicAlignmentTargets(axis, canvas, peers)
        let distance = Infinity
        let snapped = result[axis]
        const matched = new Set<number>()
        for (const target of targets) {
            for (const anchor of anchors) {
                const candidate = target - anchor
                const gap = Math.abs(position[axis] - candidate)
                if (gap * scale > GRAPHIC_SNAP_THRESHOLD_PX) continue
                matched.add(target)
                if (gap < distance) {
                    distance = gap
                    snapped = candidate
                }
            }
        }
        if (!matched.size) continue
        result[axis] = graphicProgramPixel(snapped)
        for (const target of matched) guides.push({ axis, position: graphicProgramPixel(target) })
    }
    return { position: result, guides }
}

export function graphicSnapResize(
    rect: GraphicAlignmentRect,
    handle: GraphicResizeHandle,
    canvas: readonly [number, number],
    preview: readonly [number, number],
    peers: readonly GraphicAlignmentRect[] = [],
): GraphicAlignmentRect & { guides: GraphicAlignmentGuide[] } {
    const result: GraphicAlignmentRect = {
        position: [rect.position[0], rect.position[1]],
        size: [rect.size[0], rect.size[1]],
    }
    const guides: GraphicAlignmentGuide[] = []
    for (const axis of [0, 1] as const) {
        const handles = axis === 0 ? (['l', 'r'] as const) : (['t', 'b'] as const)
        const leading = handles[0]
        const trailing = handles[1]
        const movesLeading = handle.includes(leading)
        const movesTrailing = handle.includes(trailing)
        if (movesLeading === movesTrailing) continue
        if (
            ![rect.position[axis], rect.size[axis], canvas[axis], preview[axis]].every(
                (value) => Number.isFinite(value) && value > 0,
            )
        )
            continue
        const scale = preview[axis] / canvas[axis]
        if (!Number.isFinite(scale) || scale <= 0) continue
        const leadingEdge = result.position[axis]
        const trailingEdge = leadingEdge + result.size[axis]
        const anchors = [
            { value: movesLeading ? leadingEdge : trailingEdge, factor: 1 },
            { value: leadingEdge + result.size[axis] / 2, factor: 0.5 },
        ]
        let distance = Infinity
        let shift = 0
        const matched = new Set<number>()
        for (const target of graphicAlignmentTargets(axis, canvas, peers)) {
            for (const anchor of anchors) {
                const edgeShift = (target - anchor.value) / anchor.factor
                const gap = Math.abs(edgeShift * scale)
                if (gap > GRAPHIC_SNAP_THRESHOLD_PX) continue
                matched.add(target)
                if (gap < distance) {
                    distance = gap
                    shift = edgeShift
                }
            }
        }
        if (!matched.size) continue
        if (movesTrailing) {
            result.size[axis] = Math.max(2, graphicProgramPixel(trailingEdge + shift - leadingEdge))
        } else {
            const nextSize = Math.max(2, graphicProgramPixel(trailingEdge - leadingEdge - shift))
            result.position[axis] = graphicProgramPixel(trailingEdge - nextSize)
            result.size[axis] = nextSize
        }
        for (const target of matched) guides.push({ axis, position: graphicProgramPixel(target) })
    }
    return { ...result, guides }
}

/** Keep tiny selections draggable without changing the rendered graphic size. */
export function graphicSelectionRect(
    position: readonly [number, number],
    size: readonly [number, number],
    canvas: readonly [number, number],
    preview: readonly [number, number],
) {
    if (
        ![...canvas, ...preview, ...size].every((value) => Number.isFinite(value) && value > 0) ||
        !position.every(Number.isFinite)
    )
        return undefined
    const [width, height] = size.map((value, axis) => (value * preview[axis]) / canvas[axis])
    const compact = width < 48 || height < 48
    const dimensions = [width, height].map((value, axis) =>
        compact ? Math.min(preview[axis], Math.max(48, value)) : value,
    )
    const origin = position.map((value, axis) => {
        const actual = (value * preview[axis]) / canvas[axis]
        if (!compact) return actual
        const centered = actual + ([width, height][axis] - dimensions[axis]) / 2
        return Math.max(0, Math.min(preview[axis] - dimensions[axis], centered))
    })
    return { compact, left: origin[0], top: origin[1], width: dimensions[0], height: dimensions[1] }
}
