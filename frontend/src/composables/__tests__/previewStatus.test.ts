import assert from 'node:assert/strict'
import { test } from 'node:test'
import { playoutStatusAt, type TimedPlayoutStatus } from '../previewStatus.ts'

function status(receivedAt: number, inPoint: number, out: number, elapsed: number) {
    return {
        receivedAt,
        status: { elapsed, media: { in: inPoint, out } },
    } as TimedPlayoutStatus
}

test('preview status uses the latest backend sample at a clip boundary', () => {
    const history = [status(1_000, 0, 10, 0), status(11_000, 0, 20, 0)]

    const beforeBoundary = playoutStatusAt(history, 10_500)!
    assert.equal(beforeBoundary.media.out, 10)
    assert.equal(beforeBoundary.elapsed, 9.5)
    assert.equal(beforeBoundary.progress, 95)

    const afterBoundary = playoutStatusAt(history, 11_500)!
    assert.equal(afterBoundary.media.out, 20)
    assert.equal(afterBoundary.elapsed, 0.5)
    assert.equal(afterBoundary.progress, 2.5)
})

test('preview progress advances between status samples and clamps at the clip end', () => {
    const history = [status(1_000, 10, 20, 5)]

    assert.equal(playoutStatusAt(history, 3_000)!.elapsed, 7)
    assert.equal(playoutStatusAt(history, 20_000)!.elapsed, 10)
    assert.equal(playoutStatusAt(history, 20_000)!.progress, 100)
})

test('preview status is undefined before the first sample', () => {
    assert.equal(playoutStatusAt([], 1_000), undefined)
})
