import assert from 'node:assert/strict'
import { test } from 'node:test'
import { matchRundownItem, rundownColorClass, rundownColors } from '../rundownFilter.ts'

const row = {
    title: 'Evening Bulletin',
    source: '/media/news/bulletin.mp4',
    note: 'lower third ready',
    color: 'amber',
}

test('an empty search and no color filter keep every row visible', () => {
    assert.equal(matchRundownItem(row, '', ''), true)
    assert.equal(matchRundownItem(row, '   ', ''), true)
})

test('the search matches title, file name, full source and note, case-insensitively', () => {
    assert.equal(matchRundownItem(row, 'bulletin', ''), true)
    assert.equal(matchRundownItem(row, 'EVENING', ''), true)
    assert.equal(matchRundownItem(row, 'lower third', ''), true)
    assert.equal(matchRundownItem(row, 'nope', ''), false)
})

test('a title match also finds rows whose title falls back to the file name', () => {
    const untitled = { source: 'D:\\media\\promo.mp4' }
    assert.equal(matchRundownItem(untitled, 'promo', ''), true)
    assert.equal(matchRundownItem(untitled, 'media', ''), true)
})

test('the color filter only keeps rows with that exact color', () => {
    assert.equal(matchRundownItem(row, '', 'amber'), true)
    assert.equal(matchRundownItem(row, '', 'red'), false)
    assert.equal(matchRundownItem({ source: '/a.mp4' }, '', 'amber'), false)
})

test('color and search combine with AND semantics', () => {
    assert.equal(matchRundownItem(row, 'bulletin', 'amber'), true)
    assert.equal(matchRundownItem(row, 'bulletin', 'red'), false)
    assert.equal(matchRundownItem(row, 'nope', 'amber'), false)
})

test('every palette color resolves to a text class and unknown names stay empty', () => {
    for (const color of rundownColors) {
        assert.match(rundownColorClass(color), /^text-\w+-500$/)
    }

    assert.equal(rundownColorClass('pink'), '')
    assert.equal(rundownColorClass(null), '')
    assert.equal(rundownColorClass(undefined), '')
})
