/** Fixed operator color palette for rundown rows; keep in sync with the backend. */
export const rundownColors = ['red', 'orange', 'amber', 'lime', 'cyan', 'violet'] as const

export type RundownColor = (typeof rundownColors)[number]

const colorClasses: Record<string, string> = {
    red: 'text-red-500',
    orange: 'text-orange-500',
    amber: 'text-amber-500',
    lime: 'text-lime-500',
    cyan: 'text-cyan-500',
    violet: 'text-violet-500',
}

/** Tailwind text color for a rundown color name; empty for missing names. */
export function rundownColorClass(color: string | null | undefined): string {
    return color ? (colorClasses[color] ?? '') : ''
}

export interface FilterableRundownItem {
    title?: string | null
    source: string
    note?: string | null
    color?: string | null
}

/** Case-insensitive match of a row against the queue search box and color filter. */
export function matchRundownItem(item: FilterableRundownItem, search: string, color: string): boolean {
    if (color && (item.color ?? '') !== color) return false

    const needle = search.trim().toLowerCase()

    if (!needle) return true

    const file = item.source.split(/[\\/]/).pop() ?? ''

    return [item.title ?? '', file, item.source, item.note ?? ''].some((part) =>
        part.toLowerCase().includes(needle),
    )
}
