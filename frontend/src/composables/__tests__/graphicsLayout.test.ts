import assert from 'node:assert/strict'
import { test } from 'node:test'
import {
    graphicDragPosition,
    graphicFitSize,
    graphicResizeSize,
    graphicResizeFromCorner,
    graphicResizeFromHandle,
    graphicRestorePatch,
    graphicLayoutSnapshot,
    graphicSnapPosition,
    graphicSnapResize,
    graphicSelectionRect,
} from '../graphicsLayout.ts'
import { formatLogoSize, parseLogoSize } from '../logoSize.ts'

test('graphic dragging uses program pixels instead of browser size and preserves clipping', () => {
    assert.deepEqual(graphicDragPosition([100, 50], [10, 10], [1920, 1080], [480, 270]), [140, 90])
    assert.deepEqual(graphicDragPosition([0, 0], [-5, -5], [1920, 1080], [480, 270]), [-20, -20])
    assert.deepEqual(graphicDragPosition([0, 0], [10.3, 0.4], [1920, 1080], [480, 270]), [42, 2])
})

test('collapsed previews and extreme drags cannot create invalid coordinates', () => {
    assert.deepEqual(graphicDragPosition([10, 20], [30, 40], [1920, 1080], [0, 0]), [10, 20])
    assert.deepEqual(graphicDragPosition([0, 0], [Infinity, NaN], [1920, 1080], [480, 270]), [0, 0])
    assert.deepEqual(graphicDragPosition([0, 0], [1e20, -1e20], [1920, 1080], [480, 270]), [2147483646, -2147483648])
})

test('logo sizing recognizes existing pixel, automatic and program-relative dimensions', () => {
    assert.deepEqual(parseLogoSize(''), { mode: 'original', width: '', height: '' })
    assert.deepEqual(parseLogoSize(' 320x180 '), { mode: 'pixels', width: 320, height: 180 })
    assert.deepEqual(parseLogoSize('100:-1'), { mode: 'pixels', width: 100, height: '' })
    assert.deepEqual(parseLogoSize('-1:12.5%'), { mode: 'percent', width: '', height: 12.5 })
})

test('logo sizing preserves legacy expressions and mixed units in the advanced editor', () => {
    for (const expression of ['iw:ih', 'W:-1', '100:12%', '12%:100', '100', 'Infinity%:-1']) {
        assert.equal(parseLogoSize(expression).mode, 'custom', expression)
    }
})

test('logo sizing round-trips both axes and automatic aspect ratio in existing storage format', () => {
    for (const value of ['100:-1', '-1:80', '320:180', '12.5%:-1', '-1:10%', '20%:10%']) {
        assert.equal(formatLogoSize(parseLogoSize(value)), value)
    }
    assert.equal(formatLogoSize({ mode: 'original', width: '', height: '' }), '')
    assert.equal(formatLogoSize({ mode: 'pixels', width: '', height: '' }), '-1:-1')
})

test('corner resizing stretches width and height independently in program pixels', () => {
    assert.deepEqual(graphicResizeSize([1280, 720], [80, 45], [1920, 1080], [480, 270], [3840, 2160]), [1600, 900])
    assert.deepEqual(graphicResizeSize([1280, 720], [80, 90], [1920, 1080], [480, 270], [3840, 2160]), [1600, 1080])
    assert.deepEqual(graphicResizeSize([360, 640], [-45, 80], [1920, 1080], [960, 540], [1080, 1920]), [270, 800])
    assert.deepEqual(graphicResizeSize([1280, 720], [10, 0], [1920, 1080], [480, 270]), [1320, 720])
    assert.deepEqual(graphicResizeSize([1280, 720], [0, 10], [1920, 1080], [480, 270]), [1280, 760])
})

test('edge and corner handles resize while keeping the opposite edge anchored', () => {
    const canvas: [number, number] = [1920, 1080]
    const position: [number, number] = [100, 100]
    const size: [number, number] = [400, 200]
    const source: [number, number] = [400, 200]
    assert.deepEqual(graphicResizeFromHandle(position, size, [20, 0], canvas, canvas, source, 'r'), {
        position: [100, 100],
        size: [420, 200],
    })
    assert.deepEqual(graphicResizeFromHandle(position, size, [20, 0], canvas, canvas, source, 'l'), {
        position: [120, 100],
        size: [380, 200],
    })
    assert.deepEqual(graphicResizeFromHandle(position, size, [0, 20], canvas, canvas, source, 'b'), {
        position: [100, 100],
        size: [400, 220],
    })
    assert.deepEqual(graphicResizeFromHandle(position, size, [0, 20], canvas, canvas, source, 't'), {
        position: [100, 120],
        size: [400, 180],
    })
    assert.deepEqual(graphicResizeFromHandle(position, size, [20, 20], canvas, canvas, source, 'tl'), {
        position: [120, 120],
        size: [380, 180],
    })
    assert.deepEqual(graphicResizeFromHandle(position, size, [20, 20], canvas, canvas, source, 'br'), {
        position: [100, 100],
        size: [420, 220],
    })
    assert.deepEqual(graphicResizeFromHandle(position, size, [20, 20], canvas, canvas, source, 'r', true), {
        position: [100, 100],
        size: [420, 200],
    })
})

test('locked corner resizing projects the drag onto the source aspect ratio', () => {
    assert.deepEqual(
        graphicResizeSize([1280, 720], [80, 45], [1920, 1080], [480, 270], [3840, 2160], true),
        [1600, 900],
    )
    assert.deepEqual(
        graphicResizeSize([1280, 720], [80, 90], [1920, 1080], [480, 540], [3840, 2160], true),
        [1600, 900],
    )
    assert.deepEqual(graphicResizeSize([360, 640], [45, 80], [1920, 1080], [960, 540], [1080, 1920], true), [450, 800])
    const [width, height] = graphicResizeSize([1000, 1000], [0, 0], [1280, 720], [640, 360], [16, 9], true)
    assert.ok(Math.abs(width * 9 - height * 16) <= 25, 'a stretched override must return to the source aspect ratio')
})

test('free and proportional resizing stay even and within the compositor bounds', () => {
    assert.deepEqual(graphicResizeSize([1280, 720], [1e9, 1e9], [1920, 1080], [480, 270]), [8192, 8192])
    assert.deepEqual(graphicResizeSize([1280, 720], [-1e9, -1e9], [1920, 1080], [480, 270]), [2, 2])
    assert.deepEqual(graphicResizeSize([1280, 720], [1e9, 1e9], [1920, 1080], [480, 270], [16, 9], true), [8192, 4608])
    assert.deepEqual(graphicResizeSize([1280, 720], [-1e9, -1e9], [1920, 1080], [480, 270], [16, 9], true), [4, 2])
    assert.deepEqual(graphicResizeSize([1280, 720], [10, 10], [1920, 1080], [0, 0]), [1280, 720])
    assert.deepEqual(graphicResizeSize([1280, 720], [Infinity, NaN], [1920, 1080], [480, 270]), [1280, 720])
})

test('fitting oversized and portrait sources preserves aspect and makes corner handles reachable', () => {
    assert.deepEqual(graphicFitSize([3840, 2160], [1280, 720]), [1280, 720])
    assert.deepEqual(graphicFitSize([1080, 1920], [1280, 720]), [404, 720])
    assert.deepEqual(graphicFitSize([3840, 2160], [16384, 9216]), [8192, 4608])
    assert.deepEqual(graphicFitSize([0, 0], [1280, 720]), [2, 2])
})

test('center snapping uses preview distance and shows independent alignment guides', () => {
    assert.deepEqual(graphicSnapPosition([790, 438], [320, 180], [1920, 1080], [480, 270]), {
        position: [800, 450],
        guides: [
            { axis: 0, position: 960 },
            { axis: 1, position: 540 },
        ],
    })
    assert.deepEqual(graphicSnapPosition([774, 450], [320, 180], [1920, 1080], [480, 270]), {
        position: [774, 450],
        guides: [{ axis: 1, position: 540 }],
    })
    assert.deepEqual(graphicSnapPosition([790, 430], [320, 180], [1920, 1080], [1920, 1080]), {
        position: [790, 430],
        guides: [],
    })
    assert.deepEqual(graphicSnapPosition([-100, 0], [2120, 1080], [1920, 1080], [480, 270]), {
        position: [-100, 0],
        guides: [
            { axis: 0, position: 960 },
            { axis: 1, position: 540 },
            { axis: 1, position: 0 },
            { axis: 1, position: 1080 },
        ],
    })
    assert.deepEqual(graphicSnapPosition([10, 20], [0, NaN], [1920, 1080], [0, 270]), {
        position: [10, 20],
        guides: [],
    })
})

test('edge and peer alignment snap to the nearest helper and report every matching guide', () => {
    const canvas: [number, number] = [1920, 1080]
    const preview: [number, number] = [480, 270]
    const size: [number, number] = [320, 180]

    assert.deepEqual(graphicSnapPosition([14, 300], size, canvas, preview), {
        position: [0, 300],
        guides: [{ axis: 0, position: 0 }],
    })
    assert.deepEqual(graphicSnapPosition([1598, 300], size, canvas, preview), {
        position: [1600, 300],
        guides: [{ axis: 0, position: 1920 }],
    })
    assert.deepEqual(
        graphicSnapPosition([706, 300], size, canvas, preview, [{ position: [700, 200], size: [200, 100] }]),
        {
            position: [700, 300],
            guides: [
                { axis: 0, position: 700 },
                { axis: 1, position: 300 },
            ],
        },
    )
    assert.deepEqual(
        graphicSnapPosition([586, 300], size, canvas, preview, [{ position: [700, 200], size: [200, 100] }]),
        {
            position: [580, 300],
            guides: [
                { axis: 0, position: 900 },
                { axis: 1, position: 300 },
            ],
        },
    )
    assert.deepEqual(
        graphicSnapPosition([800, 300], size, canvas, preview, [{ position: [800, 200], size: [200, 100] }]),
        {
            position: [800, 300],
            guides: [
                { axis: 0, position: 960 },
                { axis: 0, position: 800 },
                { axis: 1, position: 300 },
            ],
        },
    )
})

test('resizing snaps moving edges and centers to the same helper lines', () => {
    const canvas: [number, number] = [1920, 1080]
    const preview: [number, number] = [480, 270]

    assert.deepEqual(graphicSnapResize({ position: [100, 100], size: [846, 300] }, 'r', canvas, preview), {
        position: [100, 100],
        size: [860, 300],
        guides: [{ axis: 0, position: 960 }],
    })
    assert.deepEqual(
        graphicSnapResize({ position: [1008, 100], size: [200, 100] }, 'l', canvas, preview, [
            { position: [900, 100], size: [200, 100] },
        ]),
        {
            position: [1000, 100],
            size: [208, 100],
            guides: [
                { axis: 0, position: 1000 },
                { axis: 0, position: 1100 },
            ],
        },
    )
    assert.deepEqual(graphicSnapResize({ position: [100, 700], size: [300, 358] }, 'b', canvas, preview), {
        position: [100, 700],
        size: [300, 380],
        guides: [{ axis: 1, position: 1080 }],
    })
    assert.deepEqual(graphicSnapResize({ position: [100, 100], size: [200, 200] }, 'b', canvas, preview), {
        position: [100, 100],
        size: [200, 200],
        guides: [],
    })
})

test('layout snapshots restore position, size and crop changes', () => {
    assert.deepEqual(
        graphicRestorePatch(graphicLayoutSnapshot([100, 200], [300, 400], [10, 20, 30, 40]), [50, 60, 70, 80]),
        { position: [100, 200], size: [300, 400], crop: [10, 20, 30, 40] },
    )
    assert.deepEqual(graphicRestorePatch(graphicLayoutSnapshot([100, 200]), [50, 60, 70, 80]), {
        position: [100, 200],
        crop: null,
    })
    assert.deepEqual(graphicRestorePatch(graphicLayoutSnapshot([100, 200]), null), { position: [100, 200] })
})

test('top-left resizing anchors the bottom-right corner through growth, shrinkage and size limits', () => {
    for (const delta of [
        [-80, -45],
        [80, 45],
        [-1e9, -1e9],
        [1e9, 1e9],
    ] as const) {
        const result = graphicResizeFromCorner([100, 60], [1280, 720], delta, [1920, 1080], [480, 270], [16, 9], true)
        assert.equal(result.position[0] + result.size[0], 1380)
        assert.equal(result.position[1] + result.size[1], 780)
        assert.ok(result.size.every((value) => value >= 2 && value <= 8192 && value % 2 === 0))
    }
    assert.deepEqual(
        graphicResizeFromCorner([100, 60], [1280, 720], [-80, -45], [1920, 1080], [480, 270], [16, 9], true),
        {
            position: [-220, -120],
            size: [1600, 900],
        },
    )
    assert.deepEqual(graphicResizeFromCorner([100, 60], [1280, 720], [80, 45], [1920, 1080], [480, 270], [16, 9]), {
        position: [100, 60],
        size: [1600, 900],
    })
    assert.deepEqual(graphicResizeFromCorner([100, 60], [1280, 720], [80, 10], [1920, 1080], [480, 270], [16, 9]), {
        position: [100, 60],
        size: [1600, 760],
    })
    assert.deepEqual(
        graphicResizeFromCorner([100, 60], [1280, 720], [80, 10], [1920, 1080], [480, 270], [16, 9], false, true),
        {
            position: [100, 60],
            size: [1540, 866],
        },
    )
})

test('tiny selections expand only the interaction frame and keep a reachable drag area at canvas edges', () => {
    assert.deepEqual(graphicSelectionRect([100, 60], [16, 8], [1920, 1080], [480, 270]), {
        compact: true,
        left: 3,
        top: 0,
        width: 48,
        height: 48,
    })
    assert.deepEqual(graphicSelectionRect([1918, 1078], [2, 2], [1920, 1080], [480, 270]), {
        compact: true,
        left: 432,
        top: 222,
        width: 48,
        height: 48,
    })
    assert.deepEqual(graphicSelectionRect([0, 0], [2, 2], [1920, 1080], [20, 10]), {
        compact: true,
        left: 0,
        top: 0,
        width: 20,
        height: 10,
    })
    assert.equal(graphicSelectionRect([0, 0], [16, 8], [1920, 1080], [0, 0]), undefined)
})

test('selection handles depend on displayed size and retain exact geometry for larger graphics', () => {
    assert.deepEqual(graphicSelectionRect([100, 60], [192, 192], [1920, 1080], [480, 270]), {
        compact: false,
        left: 25,
        top: 15,
        width: 48,
        height: 48,
    })
    assert.equal(graphicSelectionRect([0, 0], [192, 192], [1920, 1080], [240, 135])?.compact, true)
    assert.equal(graphicSelectionRect([0, 0], [1000, 16], [1920, 1080], [480, 270])?.compact, true)
})
