export function browserInitialPath(path?: string): string {
    const trimmed = path?.trim() ?? ''
    return /^[a-z][a-z\d+.-]*:\/\//i.test(trimmed) ? '' : trimmed
}
