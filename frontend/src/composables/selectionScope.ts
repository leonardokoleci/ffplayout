import { ref } from 'vue'

// Which list last received a click, so keyboard selection shortcuts
// (Ctrl+A, Escape, copy/paste, Delete) act on the selection the user is
// currently working with instead of fighting between playlist, rundown and
// media browser.
export type SelectionScope = 'media' | 'playlist' | 'rundown'

const scope = ref<SelectionScope>('playlist')

export function useSelectionScope() {
    function setScope(value: SelectionScope) {
        scope.value = value
    }

    return { scope, setScope }
}
