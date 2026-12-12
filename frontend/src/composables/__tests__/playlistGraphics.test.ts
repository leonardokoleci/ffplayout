import assert from 'node:assert/strict'
import { test } from 'node:test'
import { ref, watch } from 'vue'
import { browserInitialPath } from '../browserPath.ts'
import { usePlaylistGraphicsValidation } from '../playlistGraphicsValidation.ts'
import {
    clampGraphicCrop,
    cropForAspect,
    fullGraphicCrop,
    graphicCropDragScale,
    graphicCropFromHandle,
    graphicSourceIsHtml,
    graphicSourceIsVideo,
    graphicSourceKind,
    newGraphicEvent,
    readGraphicEvents,
    validateGraphicEvents,
    type GraphicEvent,
} from '../playlistGraphics.ts'

const take = (at = 0, fields: Partial<GraphicEvent> = {}): GraphicEvent => ({
    ...newGraphicEvent('take', at, 1),
    source: 'graphics/lower-third.png',
    ...fields,
})
const codes = (events: GraphicEvent[]) => validateGraphicEvents(events).map((issue) => issue.code)

test('optional graphics and unknown fields survive the form adapter without mutation', () => {
    assert.deepEqual(readGraphicEvents(undefined), [])
    const data = [take(0, { future_setting: { enabled: true } })]
    const original = JSON.stringify(data)
    assert.equal(readGraphicEvents(data), data)
    assert.deepEqual(codes(data), [])
    assert.equal(JSON.stringify(data), original)
    for (const unsupported of [
        { future_schema: 1 },
        [{ at: 0, action: 'future_action' }],
        [null],
        [take(0, { position: [0, 'center'] } as unknown as Partial<GraphicEvent>)],
        [take(0, { fade_in: null } as any)],
    ]) {
        const snapshot = JSON.stringify(unsupported)
        assert.equal(readGraphicEvents(unsupported), undefined)
        assert.equal(JSON.stringify(unsupported), snapshot)
    }
})

test('graphic crops stay even-sized and inside their source', () => {
    assert.deepEqual(clampGraphicCrop([7, 9, 101, 99], [800, 600]), [7, 9, 102, 100])
    assert.deepEqual(clampGraphicCrop([790, 590, 100, 100], [800, 600]), [700, 500, 100, 100])
    assert.deepEqual(fullGraphicCrop([1921, 1081]), [0, 0, 1920, 1080])
})

test('plain crops keep the placed aspect ratio when the layer size changes', () => {
    assert.deepEqual(cropForAspect([100, 100, 200, 100], [2, 1], [800, 600]), [100, 100, 200, 100])
    assert.deepEqual(cropForAspect([100, 100, 200, 100], [1, 1], [800, 600]), [129, 79, 142, 142])
    assert.deepEqual(cropForAspect([100, 100, 200, 100], [4, 1], [400, 100]), [59, 15, 282, 70])
})

test('canvas crop drag scale tracks the displayed crop size', () => {
    assert.deepEqual(graphicCropDragScale([100, 100, 800, 600], [800, 600]), [1, 1])
    assert.deepEqual(graphicCropDragScale([100, 100, 800, 600], [1600, 900]), [0.5, 600 / 900])
    assert.deepEqual(graphicCropDragScale([100, 100, 800, 600], [0, 0]), [1, 1])
})

test('crop handles resize from every edge and corner', () => {
    const crop: [number, number, number, number] = [100, 100, 200, 100]
    const scale: [number, number] = [1, 1]
    const source: [number, number] = [400, 300]
    assert.deepEqual(graphicCropFromHandle(crop, [10, 0], scale, source, 'resize-r'), [100, 100, 210, 100])
    assert.deepEqual(graphicCropFromHandle(crop, [-10, 0], scale, source, 'resize-l'), [90, 100, 210, 100])
    assert.deepEqual(graphicCropFromHandle(crop, [0, -10], scale, source, 'resize-t'), [100, 90, 200, 110])
    assert.deepEqual(graphicCropFromHandle(crop, [0, 10], scale, source, 'resize-b'), [100, 100, 200, 110])
    assert.deepEqual(graphicCropFromHandle(crop, [-10, -10], scale, source, 'resize-tl'), [90, 90, 210, 110])
    assert.deepEqual(graphicCropFromHandle(crop, [10, -10], scale, source, 'resize-tr'), [100, 90, 210, 110])
    assert.deepEqual(graphicCropFromHandle(crop, [-10, 10], scale, source, 'resize-bl'), [90, 100, 210, 110])
    assert.deepEqual(graphicCropFromHandle(crop, [10, 10], scale, source, 'resize-br'), [100, 100, 210, 110])
    assert.deepEqual(graphicCropFromHandle(crop, [-200, 0], scale, source, 'resize-l'), [0, 100, 400, 100])
})

test('aspect-locked crop handles resize without changing the placed aspect', () => {
    const crop: [number, number, number, number] = [100, 100, 200, 100]
    const aspect: [number, number] = [2, 1]
    const source: [number, number] = [400, 300]
    assert.deepEqual(graphicCropFromHandle(crop, [44, 0], [1, 1], source, 'resize-r', aspect), [100, 95, 220, 110])
    assert.deepEqual(graphicCropFromHandle(crop, [0, 22], [1, 1], source, 'resize-b', aspect), [90, 100, 220, 110])
    assert.deepEqual(
        graphicCropFromHandle(crop, [44, 44], [1, 1], source, 'resize-br', aspect),
        [100, 100, 266, 134],
    )
    assert.deepEqual(graphicCropFromHandle(crop, [10, 10], [1, 1], source, 'move', aspect), [110, 110, 200, 100])
})

test('finite presentations free the layer at their exact end', () => {
    const first = take(0, { fade_in: 0.5, hold: 4, fade_out: 0.5 })
    assert.deepEqual(codes([first, take(5)]), [])
    assert.ok(codes([first, take(4.999)]).includes('activeLayer'))
    // Source completion does not retire an indefinite layer presentation.
    assert.ok(codes([take(0, { source_repeat: 1, source_end: 'hide' }), take(20)]).includes('activeLayer'))
})

test('Stop ends a finite presentation and cannot be extended by a second Stop', () => {
    const held = take(0, { hold: 1, fade_out: 1 })
    assert.deepEqual(codes([held, { at: 0.5, action: 'stop', layer: 1 }, take(1.5)]), [])
    assert.ok(codes([held, { at: 0.5, action: 'stop', layer: 1 }, take(1.499)]).includes('activeLayer'))
    assert.deepEqual(
        codes([
            take(0, { fade_in: 1, fade_out: 2 }),
            { at: 0.5, action: 'stop', layer: 1 },
            { at: 1, action: 'stop', layer: 1 },
            take(2.5),
        ]),
        [],
    )
})

test('equal-time Clear/Take preserves declaration order and other inactive-layer operations are rejected', () => {
    assert.deepEqual(codes([take(), { at: 1, action: 'clear', layer: 1 }, take(1)]), [])
    assert.ok(codes([take(), take(1), { at: 1, action: 'clear', layer: 1 }]).includes('activeLayer'))
    assert.deepEqual(codes([take(), { at: 1, action: 'clear_all' }, take(1)]), [])
    for (const action of ['update', 'visibility', 'stop', 'clear'] as const)
        assert.ok(codes([{ at: 0, action, layer: 9, visible: false }]).includes('unknownLayer'))
})

test('source repeat validation, malformed numbers and microsecond ordering match the playlist contract', () => {
    for (const count of [0, -1, 1.5, NaN, Infinity])
        assert.ok(codes([take(0, { source_repeat: count })]).includes('repeat'))
    assert.ok(codes([take(NaN)]).includes('time'))
    assert.ok(codes([take(0, { opacity: NaN })]).includes('opacity'))
    assert.ok(codes([take(0, { size: [101, 100] })]).includes('size'))
    assert.ok(codes([take(0, { position: [0x8000_0000, 0] })]).includes('position'))
    assert.ok(codes([take(2), { at: 1, action: 'clear_all' }]).includes('order'))
    assert.deepEqual(codes([take(0.00000049), { at: 0, action: 'clear_all' }]), [])
})

test('bounded event and active-layer counts are enforced', () => {
    assert.ok(codes(Array.from({ length: 257 }, (_, at) => ({ at, action: 'clear_all' }))).includes('eventLimit'))
    assert.ok(codes(Array.from({ length: 257 }, (_, layer) => take(0, { layer }))).includes('layerLimit'))
})

test('shortened clips ignore later layer operations instead of corrupting their timeline', () => {
    const events: GraphicEvent[] = [take(), { at: 5, action: 'clear', layer: 999 }, take(6)]
    assert.deepEqual(validateGraphicEvents(events, 5), [])
    assert.ok(validateGraphicEvents(events, 10).some((issue) => issue.code === 'unknownLayer'))
    assert.equal(events.length, 3, 'trimming must not delete future actions from stored JSON')
})

test('extending or moving In exposes conflicting takes and updates the save gate without editing graphics', (t) => {
    const original = [take(0), take(6)]
    const value = ref<unknown>(original)
    const input = ref(0)
    const output = ref(5)
    const state = usePlaylistGraphicsValidation(
        () => value.value,
        () => output.value - input.value,
    )
    const reported: boolean[] = []
    const stop = watch(state.canSave, (valid) => reported.push(valid), { flush: 'sync', immediate: true })
    t.after(stop)
    assert.equal(state.canSave.value, true)
    output.value = 10
    assert.equal(state.modified.value, false)
    assert.equal(state.canSave.value, false)
    assert.ok(state.issues.value.some((issue) => issue.code === 'activeLayer'))
    input.value = 5
    assert.equal(state.canSave.value, true)
    input.value = 0
    assert.equal(state.canSave.value, false)
    output.value = 5
    assert.equal(state.canSave.value, true)
    assert.deepEqual(reported, [true, false, true, false, true])
    assert.equal(JSON.stringify(value.value), JSON.stringify(original), 'timing edits must not rewrite actions')
})

test('initially invalid or unsupported JSON can still be preserved until its graphics are edited', () => {
    for (const original of [{ future_schema: true }, [take(0), take(1)]]) {
        const value = ref<unknown>(original)
        const duration = ref(10)
        const state = usePlaylistGraphicsValidation(
            () => value.value,
            () => duration.value,
        )
        assert.equal(state.canSave.value, true)
        duration.value = 20
        assert.equal(state.canSave.value, true)
        assert.equal(JSON.stringify(value.value), JSON.stringify(original))
        state.modified.value = true
        assert.equal(state.canSave.value, false)
        value.value = []
        assert.equal(state.canSave.value, true)
    }
})

test('ignored take semantics do not block edits to a visible graphic, but activating the future take does', () => {
    const value = ref<unknown>([
        take(0),
        take(20, {
            layer: 2,
            source_repeat: 'forever',
            hold: null,
            source: 'https://example.invalid/overlay.png',
            opacity: 2,
            size: [101, 100],
            fade_in: -1,
        }),
    ])
    const original = JSON.stringify(value.value)
    const duration = ref(10)
    const state = usePlaylistGraphicsValidation(
        () => value.value,
        () => duration.value,
    )
    assert.deepEqual(state.issues.value, [])
    state.modified.value = true
    value.value = (value.value as GraphicEvent[]).map((event, index) =>
        index === 0 ? { ...event, opacity: 0.8 } : event,
    )
    assert.equal(state.canSave.value, true)
    assert.equal(JSON.stringify((value.value as GraphicEvent[])[1]), JSON.stringify(JSON.parse(original)[1]))
    duration.value = 21
    assert.equal(state.canSave.value, false)
    assert.ok(state.issues.value.some((issue) => issue.index === 1))
})

test('ignored events still require valid JSON field types, times and declaration ordering', () => {
    assert.ok(validateGraphicEvents([take(20, { source_repeat: 0 })], 10).some((issue) => issue.code === 'repeat'))
    assert.ok(
        validateGraphicEvents([take(20, { position: [0x8000_0000, 0] })], 10).some(
            (issue) => issue.code === 'position',
        ),
    )
    assert.ok(validateGraphicEvents([take(20, { fade_in: NaN })], 10).some((issue) => issue.code === 'time'))
    assert.ok(validateGraphicEvents([take(NaN)], 10).some((issue) => issue.code === 'time'))
    assert.ok(validateGraphicEvents([take(20), take(19)], 10).some((issue) => issue.code === 'order'))
    assert.ok(
        validateGraphicEvents([{ at: 20, action: 'visibility', layer: 1 }], 10).some(
            (issue) => issue.code === 'visible',
        ),
    )
})

test('total duration includes both fades and determines retake boundaries', () => {
    const first = take(0, { duration: 10, fade_in: 1, fade_out: 1 })
    assert.deepEqual(codes([first, take(10)]), [])
    assert.ok(codes([first, take(9.9)]).includes('activeLayer'))
    assert.ok(codes([take(0, { duration: 10, hold: 8 })]).includes('duration'))
    assert.deepEqual(codes([take(0, { duration: 1, fade_in: 1, fade_out: 1 }), take(1)]), [])
    assert.deepEqual(codes([take(0, { duration: 2, fade_in: 0.5, fade_out: 0.5 }), take(2)]), [])
    assert.equal(readGraphicEvents([take(0, { duration: '10' as unknown as number })]), undefined)
})

test('implicit clip duration fits fades before validating a stopped layer retake', () => {
    const events = [take(0, { fade_in: 2, fade_out: 2 }), { at: 0.25, action: 'stop' as const, layer: 1 }, take(0.75)]
    assert.deepEqual(validateGraphicEvents(events, 1), [])
})

test('explicit and legacy durations fit shortened clips before Stop and retake validation', () => {
    for (const timing of [{ duration: 10 }, { hold: 8 }]) {
        const events: GraphicEvent[] = [
            take(0, { ...timing, fade_in: 1, fade_out: 1 }),
            { at: 0.1, action: 'stop', layer: 1 },
            take(0.4),
        ]
        assert.deepEqual(validateGraphicEvents(events, 0.6), [])
        assert.ok(validateGraphicEvents(events, 5).some((issue) => issue.code === 'activeLayer'))
    }
})

test('scaling filter defaults to bilinear, round-trips every option and rejects invalid wire values', () => {
    assert.equal(newGraphicEvent('take').scale_filter, 'bilinear')
    for (const filter of ['fast', 'bicubic', 'lanczos', 'nearest'] as const) {
        const events = [take(0, { scale_filter: filter })]
        assert.equal(readGraphicEvents(events)?.[0]?.scale_filter, filter)
        assert.deepEqual(codes(events), [])
    }

    const legacy = [take(0, { high_quality: false })]
    delete legacy[0]!.scale_filter
    assert.equal(readGraphicEvents(legacy)?.[0]?.high_quality, false)
    assert.deepEqual(codes(legacy), [])

    for (const invalid of [null, 0, 'sharp', 'Bilinear']) {
        assert.equal(
            readGraphicEvents([take(0, { scale_filter: invalid } as unknown as Partial<GraphicEvent>)]),
            undefined,
        )
    }

    for (const invalid of [null, 0, 'high']) {
        assert.equal(
            readGraphicEvents([take(0, { high_quality: invalid } as unknown as Partial<GraphicEvent>)]),
            undefined,
        )
    }
})

test('HTML timing fields round-trip and reject out-of-range values', () => {
    const created = newGraphicEvent('take')
    assert.equal(created.html_fps, 60)
    assert.equal(created.capture_interval_ms, 100)
    const timed = [take(0, { html_fps: 30, capture_interval_ms: 200 })]
    assert.equal(readGraphicEvents(timed)?.[0]?.html_fps, 30)
    assert.equal(readGraphicEvents(timed)?.[0]?.capture_interval_ms, 200)
    assert.deepEqual(codes(timed), [])
    assert.ok(readGraphicEvents([take()]))
    for (const invalid of [null, 0, 121, 30.5, 'high']) {
        assert.equal(
            readGraphicEvents([take(0, { html_fps: invalid } as unknown as Partial<GraphicEvent>)]),
            undefined,
        )
    }
    for (const invalid of [null, 15, 1001, 100.5, 'low']) {
        assert.equal(
            readGraphicEvents([take(0, { capture_interval_ms: invalid } as unknown as Partial<GraphicEvent>)]),
            undefined,
        )
    }
})

test('source classification drives browser, animation and still-image controls', () => {
    for (const source of [
        'https://example.invalid/overlay',
        'http://example.invalid/overlay.html?v=2',
        'graphics/lower-third.HTM#fragment',
    ]) {
        assert.equal(graphicSourceIsHtml(source), true)
        assert.equal(graphicSourceKind(source), 'browser')
        assert.equal(graphicSourceIsVideo(source), false)
    }

    for (const source of ['graphics/loop.gif', 'graphics/watermark.mp4?v=2', 'graphics/clip.MKV']) {
        assert.equal(graphicSourceKind(source), 'animated')
        assert.equal(graphicSourceIsVideo(source), !source.toLowerCase().includes('.gif'))
    }

    for (const source of [undefined, '', 'graphics/logo.png', 'graphics/photo.JPEG', 'graphics/still.webp']) {
        assert.equal(graphicSourceKind(source), 'image')
        assert.equal(graphicSourceIsHtml(source), false)
        assert.equal(graphicSourceIsVideo(source), false)
    }

    assert.equal(graphicSourceKind('graphics/still.avif'), 'image')
    assert.equal(graphicSourceKind('graphics/loop.avif', 2), 'animated')
})

test('graphics file browser opens at the root for URL sources', () => {
    assert.equal(browserInitialPath('  https://example.invalid/overlay.html?v=2  '), '')
    assert.equal(browserInitialPath('HTTP://example.invalid/overlay'), '')
    assert.equal(browserInitialPath('ftp://example.invalid/overlay'), '')
    assert.equal(browserInitialPath(' C:\\media\\logo.png '), 'C:\\media\\logo.png')
    assert.equal(browserInitialPath('graphics/lower-third.png'), 'graphics/lower-third.png')
})

test('graphics animation accepts the runtime presets and easings', () => {
    const presets = [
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
    ] as const
    const easings = [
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
    ] as const
    for (const preset of presets) {
        for (const easing of easings) {
            const event = take(0, {
                animation: { in: { preset, duration: 0.25, easing, distance: 20 } },
            })
            assert.deepEqual(codes([event]), [])
        }
    }
    assert.deepEqual(
        codes([take(0, { animation: { in: { preset: 'bounce' as 'fade', duration: 0 } } })]),
        ['animation'],
    )
})
