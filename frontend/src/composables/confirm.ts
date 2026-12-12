import { reactive, readonly } from 'vue'

export interface ConfirmOptions {
    title?: string
    message: string
}

interface ConfirmState {
    open: boolean
    title: string
    message: string
}

const state = reactive<ConfirmState>({ open: false, title: '', message: '' })
let resolveCurrent: ((result: boolean) => void) | undefined

export const confirmState = readonly(state)

/** Promise-based replacement for window.confirm, backed by the shared custom dialog. */
export function confirmDialog(options: ConfirmOptions): Promise<boolean> {
    resolveCurrent?.(false)

    state.title = options.title ?? ''
    state.message = options.message
    state.open = true

    return new Promise<boolean>((resolve) => {
        resolveCurrent = resolve
    })
}

export function settleConfirm(result: boolean) {
    if (!state.open) return

    state.open = false

    const resolve = resolveCurrent
    resolveCurrent = undefined
    resolve?.(result)
}
