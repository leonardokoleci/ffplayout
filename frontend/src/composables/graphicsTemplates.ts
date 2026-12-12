import { authFetch, authFetchRaw } from './authFetch'
import type { GraphicEvent } from './playlistGraphics'

export interface GraphicsTemplate {
    id: number
    name: string
    created: string
}

export interface GraphicsTemplateLayer {
    name?: string
    settings: GraphicEvent
    running?: boolean
    visible?: boolean
}

export interface GraphicsTemplateDetail extends GraphicsTemplate {
    layers: GraphicsTemplateLayer[]
}

export function listGraphicsTemplates(): Promise<GraphicsTemplateDetail[]> {
    return authFetch<GraphicsTemplateDetail[]>('/api/graphics/templates')
}

export function saveGraphicsTemplate(name: string, layers: GraphicsTemplateLayer[]): Promise<void> {
    return authFetch('/api/graphics/templates', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name, layers }),
    }).then(() => undefined)
}

export function deleteGraphicsTemplate(id: number): Promise<void> {
    return authFetch(`/api/graphics/templates/${id}`, { method: 'DELETE' }).then(() => undefined)
}

export async function downloadGraphicsTemplate(id: number, name: string): Promise<void> {
    const response = await authFetchRaw(`/api/graphics/templates/${id}/download`)
    if (!response.ok) throw new Error(`Template download failed (${response.status})`)

    const blob = await response.blob()
    const url = URL.createObjectURL(blob)
    const link = document.createElement('a')
    link.href = url
    link.download = `${name.replace(/[^\w.-]+/g, '_') || 'template'}.json`
    document.body.appendChild(link)
    link.click()
    link.remove()
    URL.revokeObjectURL(url)
}
